//go:build windows

package services

import (
	"log"
	"runtime"
	"sync/atomic"
	"syscall"
	"unsafe"
)

const (
	altWHKeyboardLL = 13
	altHCAction     = 0
	altVKTab        = 0x09
	altVKEscape     = 0x1B
	altVKMenu       = 0x12
	altVKLWin       = 0x5B
	altVKRWin       = 0x5C
	altLLKHFUp      = 0x80
	altWMQuit       = 0x0012
)

var altTabActive atomic.Bool
var altPhysicallyHeld atomic.Bool

// overlayEscapeTrigger, ServiceStartup içinde CloseOverlay'e bağlanır. Overlay
// görünürken ESC tuşu WebView'in klavye odağından bağımsız olarak çalışsın diye
// düşük seviye kancadan çağrılır.
var overlayEscapeTrigger func()

func requestOverlayClose() {
	if overlayEscapeTrigger != nil {
		go overlayEscapeTrigger()
	}
}

var (
	altTabHookHandle atomic.Uintptr
	altTabThreadID   atomic.Uint32
)

var (
	procSetWHExW       = user32.NewProc("SetWindowsHookExW")
	procUnhookWHExW    = user32.NewProc("UnhookWindowsHookExW")
	procCallNextHookEx = user32.NewProc("CallNextHookEx")
	procGetMsgAlt      = user32.NewProc("GetMessageW")
	procPostThreadMsg  = user32.NewProc("PostThreadMessageW")
	procGetThreadID    = syscall.NewLazyDLL("kernel32.dll").NewProc("GetCurrentThreadId")
)

type altKBD struct {
	vkCode   uint32
	scanCode uint32
	flags    uint32
	time     uint32
	extra    uintptr
}
type altMsg struct {
	hwnd    uintptr
	message uint32
	wParam  uintptr
	lParam  uintptr
	time    uint32
	pt      struct{ x, y int32 }
}

func altLowLevelHook(nCode int32, wParam uintptr, lParam uintptr) uintptr {
	if nCode == altHCAction {
		k := (*altKBD)(unsafe.Pointer(lParam))

		// PrintScreen tuşu için ayrı bir kanca kurmak yerine aynı kancayı
		// kullanıyoruz (bkz. printscreen.go).
		if handlePrintScreenKey(k) {
			return 1
		}

		if altTabActive.Load() {
			isKeyUp := k.flags&altLLKHFUp != 0

			// Overlay açıkken ESC her durumda kapatır. WebView henüz klavye
			// odağını almadıysa JS keydown olayı gelmiyordu; bu yüzden tuşu
			// burada yakalayıp Windows'a iletmiyoruz.
			if k.vkCode == altVKEscape && !isKeyUp {
				requestOverlayClose()
				return 1
			}

			if k.vkCode == altVKMenu {
				if isKeyUp {
					altPhysicallyHeld.Store(false)
				} else {
					altPhysicallyHeld.Store(true)
				}
				return 1
			}
			if k.vkCode == altVKLWin || k.vkCode == altVKRWin {
				return 1
			}
			if (k.vkCode == altVKTab || k.vkCode == altVKEscape) && altPhysicallyHeld.Load() {
				return 1
			}
		}
	}
	next, _, _ := procCallNextHookEx.Call(0, uintptr(nCode), wParam, lParam)
	return next
}

var altLowLevelHookCB = syscall.NewCallback(altLowLevelHook)

func (t *ScreenshotService) startAltTabBlocker() {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	tid, _, _ := procGetThreadID.Call()
	altTabThreadID.Store(uint32(tid))

	hook, _, err := procSetWHExW.Call(
		altWHKeyboardLL,
		altLowLevelHookCB,
		0,
		0,
	)
	if hook == 0 {
		log.Printf("AltTab blok hook kurulamadı: %v", err)
		return
	}
	altTabHookHandle.Store(hook)
	log.Printf("AltTab blok hook kuruldu (tid=%d)", tid)

	var m altMsg
	for {
		got, _, _ := procGetMsgAlt.Call(uintptr(unsafe.Pointer(&m)), 0, 0, 0)
		if int32(got) <= 0 {
			break
		}
	}
	procUnhookWHExW.Call(hook)
	altTabHookHandle.Store(0)
	log.Printf("AltTab blok hook kaldırıldı")
}
func (t *ScreenshotService) stopAltTabBlocker() {
	altTabActive.Store(false)
	altPhysicallyHeld.Store(false)
	if id := altTabThreadID.Load(); id != 0 {
		procPostThreadMsg.Call(uintptr(id), altWMQuit, 0, 0)
	}
}
