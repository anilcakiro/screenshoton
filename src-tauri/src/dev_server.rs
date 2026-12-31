//! Starts the Vite dev server automatically when the app is launched in debug mode.
//!
//! The Tauri CLI runs `beforeDevCommand`, but running the app straight from Cargo
//! (for example the Ruststudio debugger) skips that hook. Debug builds load the
//! frontend from `devUrl` (`http://localhost:5173`), so without a running dev server
//! the window opens blank. This module makes sure the server is up before Tauri starts.
//!
//! On Windows the spawned `cmd /C npm run dev` runs hidden (no console window) and
//! is placed in a kill-on-close job object, so the whole `cmd` -> `npm` -> `node`
//! tree ends together with the app, even when the app is killed hard.

use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Host the Vite dev server listens on (must match `build.devUrl` in tauri.conf.json).
const DEV_HOST: &str = "localhost";

/// Port the Vite dev server listens on (must match `build.devUrl` in tauri.conf.json).
const DEV_PORT: u16 = 5173;

/// Address used in error messages.
const DEV_ADDR: &str = "localhost:5173";

/// How long to wait for Vite to start listening before giving up.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// Windows `CREATE_NO_WINDOW` creation flag: starts a console program without a console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// Windows job object that owns the dev server's process tree.
#[cfg(windows)]
mod win_job {
    //! Job object configured to terminate every member when its handle closes.

    use std::ffi::c_void;
    use std::mem::size_of;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::process::Child;

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

    /// Owns a job object configured to kill every member when the handle closes.
    #[derive(Debug)]
    pub struct Job(OwnedHandle);

    impl Job {
        /// Creates a kill-on-close job and assigns `child` to it.
        pub fn attach(child: &Child) -> Result<Self, String> {
            // An anonymous job needs no security attributes or name.
            // SAFETY: `CreateJobObjectW` takes no pointers beyond the optional attributes.
            let raw = unsafe { CreateJobObjectW(None, None) }
                .map_err(|error| format!("CreateJobObjectW başarısız: {error}"))?;
            // SAFETY: `raw` is a freshly created, valid job handle that we exclusively own.
            let job = unsafe { OwnedHandle::from_raw_handle(raw.0) };

            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: `limits` has the matching type and lives until the call returns.
            let configured = unsafe {
                SetInformationJobObject(
                    HANDLE(job.as_raw_handle()),
                    JobObjectExtendedLimitInformation,
                    &limits as *const _ as *const c_void,
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            configured.map_err(|error| format!("SetInformationJobObject başarısız: {error}"))?;

            // SAFETY: the child is alive, so its pid names a valid process.
            let process =
                unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, child.id()) }
                    .map_err(|error| format!("OpenProcess başarısız: {error}"))?;
            // SAFETY: both handles are valid; `process` is closed right after the call.
            let assigned =
                unsafe { AssignProcessToJobObject(HANDLE(job.as_raw_handle()), process) };
            // SAFETY: `process` came from `OpenProcess` and is no longer needed.
            let _ = unsafe { CloseHandle(process) };
            assigned.map_err(|error| format!("AssignProcessToJobObject başarısız: {error}"))?;

            Ok(Self(job))
        }

        /// Ends every process in the job immediately.
        pub fn terminate(&self) {
            // SAFETY: the job handle stays valid while `self` is alive.
            let _ = unsafe { TerminateJobObject(HANDLE(self.0.as_raw_handle()), 1) };
        }
    }
}

/// A dev server process started by this run, kept so it can be stopped on exit.
#[derive(Debug)]
pub struct DevServer {
    /// The spawned `npm run dev` process, taken out once it has been stopped.
    child: Option<Child>,
    /// Job owning the spawned process tree so it dies with the app.
    #[cfg(windows)]
    job: Option<win_job::Job>,
}

impl DevServer {
    /// Wraps the spawned child and, on Windows, places it in a kill-on-close job.
    fn new(child: Child) -> Self {
        #[cfg(windows)]
        let job = match win_job::Job::attach(&child) {
            Ok(job) => Some(job),
            Err(error) => {
                // Falling back to `taskkill` on exit still works for normal quits.
                eprintln!("dev server iş nesnesine bağlanamadı: {error}");
                None
            }
        };
        #[cfg(windows)]
        {
            Self {
                child: Some(child),
                job,
            }
        }
        #[cfg(not(windows))]
        {
            Self { child: Some(child) }
        }
    }

    pub fn ensure() -> Result<Option<Self>, String> {
        // Reuse an existing server instead of fighting over the strict Vite port.
        if dev_server_is_up() {
            return Ok(None);
        }

        // Locate the frontend folder that actually holds the Vite app.
        let frontend_dir = find_frontend_dir()?;

        // Spawn the dev server with the same environment the app will be built in.
        let child = spawn_dev_server(&frontend_dir)?;
        let mut server = Self::new(child);

        // Wait for Vite to listen, failing fast if the process dies early.
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if dev_server_is_up() {
                return Ok(Some(server));
            }

            let exited = match server.child.as_mut() {
                Some(child) => child
                    .try_wait()
                    .map_err(|error| format!("failed to poll npm run dev: {error}"))?,
                None => None,
            };
            if let Some(status) = exited {
                return Err(format!(
                    "`npm run dev` in {} exited early with {status}",
                    frontend_dir.display()
                ));
            }

            if Instant::now() >= deadline {
                server.stop();
                return Err(format!(
                    "timed out waiting for {DEV_ADDR} after {}s",
                    START_TIMEOUT.as_secs()
                ));
            }

            thread::sleep(Duration::from_millis(150));
        }
    }

    /// Stops the spawned dev server, including the node process it started.
    pub fn stop(&mut self) {
        // Take the child so a later Drop does not try to stop it twice.
        let Some(mut child) = self.child.take() else {
            return;
        };

        #[cfg(windows)]
        {
            if let Some(job) = self.job.take() {
                // Terminating the job kills cmd, npm and node in one step.
                job.terminate();
            } else {
                // Fallback when the job could not be created: `taskkill /T`
                // also ends the node child, hidden so no console window flashes.
                let pid = child.id().to_string();
                let mut command = Command::new("taskkill");
                command
                    .args(["/PID", &pid, "/T", "/F"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                use std::os::windows::process::CommandExt;
                command.creation_flags(CREATE_NO_WINDOW);
                let _ = command.status();
            }
        }

        // Stop and reap the direct child in case the tree kill was not needed.
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for DevServer {
    /// Makes sure the dev server is stopped if the app exits without an explicit stop.
    fn drop(&mut self) {
        self.stop();
    }
}

/// Returns whether something is already accepting connections on the dev address.
///
/// Resolves `localhost` to every address it maps to, because Vite on Windows binds
/// to IPv6 `::1` only, which a plain `127.0.0.1` check would miss.
fn dev_server_is_up() -> bool {
    let Ok(addrs) = (DEV_HOST, DEV_PORT).to_socket_addrs() else {
        return false;
    };

    addrs
        .into_iter()
        .any(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok())
}

/// Finds the Vite frontend folder relative to this crate.
///
/// The frontend lives inside the project folder (`../frontend` from
/// `src-tauri`); `../../frontend` is kept as a fallback for the sibling layout.
/// The one with a `package.json` wins.
fn find_frontend_dir() -> Result<PathBuf, String> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let candidates = [
        manifest_dir.join("..").join("frontend"),
        manifest_dir.join("..").join("..").join("frontend"),
    ];

    for candidate in &candidates {
        if candidate.join("package.json").is_file() {
            return Ok(candidate.clone());
        }
    }

    Err(format!(
        "could not find a frontend folder with package.json (tried {})",
        candidates
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// Spawns `npm run dev` in the frontend folder, inheriting its output.
fn spawn_dev_server(frontend_dir: &Path) -> Result<Child, String> {
    let mut command = if cfg!(windows) {
        // npm is a .cmd shim on Windows, so it has to run through cmd.
        let mut command = Command::new("cmd");
        command.args(["/C", "npm run dev"]);
        command
    } else {
        let mut command = Command::new("npm");
        command.args(["run", "dev"]);
        command
    };

    command
        .current_dir(frontend_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    // Hide the cmd console; logs still reach the parent's inherited handles.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    command.spawn().map_err(|error| {
        format!(
            "failed to start `npm run dev` in {}: {error}",
            frontend_dir.display()
        )
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::windows::process::CommandExt;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    /// Reports whether `pid` still names a live process.
    fn process_is_alive(pid: u32) -> bool {
        // SAFETY: OpenProcess only reads the process table; the handle is closed below.
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return false;
        };
        // SAFETY: `handle` came from OpenProcess and is no longer needed.
        let _ = unsafe { CloseHandle(handle) };
        true
    }

    #[test]
    fn terminating_job_kills_attached_child() {
        let mut child = Command::new("cmd")
            .args(["/C", "ping", "-n", "30", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn hidden dummy child");
        let job = win_job::Job::attach(&child).expect("attach child to kill-on-close job");

        job.terminate();

        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait().expect("poll dummy child").is_none() {
            assert!(
                Instant::now() < deadline,
                "job termination did not end the attached child"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn dropping_job_kills_grandchild() {
        // The grandchild writes its own pid, so the test can tell that a
        // process below the directly attached `cmd.exe` was killed as well.
        let pid_file =
            std::env::temp_dir().join(format!("screenshoton-job-test-{}.pid", std::process::id()));
        let script_file =
            std::env::temp_dir().join(format!("screenshoton-job-test-{}.ps1", std::process::id()));
        let _ = fs::remove_file(&pid_file);
        fs::write(
            &script_file,
            "$PID | Set-Content -Encoding ascii $env:SCREENSHOTON_TEST_PID_FILE\nStart-Sleep -Seconds 30\n",
        )
        .expect("write grandchild script");

        let mut child = Command::new("cmd")
            .args([
                "/C",
                "powershell",
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script_file)
            .env("SCREENSHOTON_TEST_PID_FILE", &pid_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn hidden cmd/powershell tree");
        let job = win_job::Job::attach(&child).expect("attach cmd to kill-on-close job");

        let deadline = Instant::now() + Duration::from_secs(15);
        let grandchild_pid = loop {
            if let Ok(text) = fs::read_to_string(&pid_file) {
                if let Ok(pid) = text.trim().parse::<u32>() {
                    break pid;
                }
            }
            assert!(
                Instant::now() < deadline,
                "grandchild never wrote its pid file"
            );
            thread::sleep(Duration::from_millis(50));
        };
        assert!(
            process_is_alive(grandchild_pid),
            "grandchild should be running"
        );

        // Closing the job handle (what Windows does when the app process dies
        // hard) must terminate every process in the job.
        drop(job);

        let deadline = Instant::now() + Duration::from_secs(5);
        while process_is_alive(grandchild_pid) {
            assert!(
                Instant::now() < deadline,
                "dropping the job handle did not kill the grandchild"
            );
            thread::sleep(Duration::from_millis(20));
        }
        let _ = child.wait();
        let _ = fs::remove_file(&pid_file);
        let _ = fs::remove_file(&script_file);
    }
}
