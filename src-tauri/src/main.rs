// GUI subsystem in both debug and release builds: launching the debug exe
// straight from `target\debug` must not open a console window. Debug logs still
// reach stderr when the exe is started from a terminal that passes handles.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    screenshoton_lib::run()
}
