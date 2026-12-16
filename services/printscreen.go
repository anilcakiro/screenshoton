//go:build windows

package services

import (
	"log"
	"sync/atomic"
	"syscall"
	"time"
	"unsafe"

	"golang.org/x/sys/windows/registry"
)

// Windows, PrintScreen tuşunu varsayılan olarak "Ekran Alıntısı Aracı"na
// atadığı için RegisterHotKey(VK_SNAPSHOT) çoğu sistemde başarısız oluyor.
// Bu yüzden tuşu düşük seviye klavye kancasıyla (blockKey.go) dinliyoruz.
// "PrintScreen tuşunu devral" ayarı açıkken:
//   - HKCU\Control Panel\Keyboard\PrintScreenKeyForSnippingEnabled = 0 yazılır
//   - basılan tuş Windows'a hiç iletilmez, sadece bu uygulama yakalar.
const (
	vkSnapshot = 0x2C // VK_SNAPSHOT

	printScreenCooldown = 400 * time.Millisecond
	snippingRegValue    = "PrintScreenKeyForSnippingEnabled"
	snippingRegKey      = `Control Panel\Keyboard`
)

var (
	// Ayar açık mı (Windows'un PrintScreen davranışı kapatıldı mı)?
	printScreenOwned atomic.Bool
	// Global yakalama kısayolu yalnızca PrintScreen mi?
	printScreenHotkey atomic.Bool
	// Otomatik tekrar (auto-repeat) yüzünden art arda tetiklemeyi engeller.
	printScreenLastFire atomic.Int64
)

// printScreenTrigger, ServiceStartup içinde TriggerCapture'a bağlanır ve
// kanca kurulmadan önce atanır.
var printScreenTrigger func()

var (
	procGetAsyncKeyState   = user32.NewProc("GetAsyncKeyState")
	procSendNotifyMessageW = user32.NewProc("SendNotifyMessageW")
)

// anyModifierDown, kanca çağrısı sırasında Ctrl/Alt/Shift/Win tuşlarından
// birinin basılı olup olmadığını söyler. Modifier'lı kombinasyonlar
// (örn. Ctrl+PrintScreen) RegisterHotKey ile çalışmaya devam eder.
func anyModifierDown() bool {
	for _, vk := range []uintptr{0x11 /* CTRL */, 0x12 /* ALT */, 0x10 /* SHIFT */, 0x5B /* LWIN */, 0x5C /* RWIN */} {
		state, _, _ := procGetAsyncKeyState.Call(vk)
		if state&0x8000 != 0 {
			return true
		}
	}
	return false
}

// handlePrintScreenKey, klavye kancasından çağrılır. Tuşu işlediyse true
// döner ve kanca tuşu Windows'a iletmez.
func handlePrintScreenKey(k *altKBD) bool {
	if k.vkCode != vkSnapshot {
		return false
	}

	owned := printScreenOwned.Load()
	isKeyUp := k.flags&altLLKHFUp != 0

	if isKeyUp {
		// Sadece bizim yuttuğumuz basımın bırakılmasını da yut.
		return owned
	}
	if anyModifierDown() {
		return false
	}
	if !owned && !printScreenHotkey.Load() {
		return false
	}

	now := time.Now()
	if now.UnixNano()-printScreenLastFire.Load() >= int64(printScreenCooldown) {
		printScreenLastFire.Store(now.UnixNano())
		if printScreenTrigger != nil {
			go printScreenTrigger()
		}
	}

	// Devralma kapalıysa tuşu engellemeyiz; Windows da kendi davranışını
	// sürdürür (kullanıcı bilinçli olarak kapatmıştır).
	return owned
}

// applyPrintScreenOwnership, ayarı hem Windows kayıt defterine hem de
// kancaya uygular.
func applyPrintScreenOwnership(enabled bool) {
	if err := setSnippingPrintScreenEnabled(!enabled); err != nil {
		log.Printf("PrintScreen kayıt defteri ayarı uygulanamadı: %v", err)
	}
	printScreenOwned.Store(enabled)
	if enabled {
		log.Printf("PrintScreen tuşu devralındı (Windows Ekran Alıntısı kısayolu kapatıldı)")
	} else {
		log.Printf("PrintScreen tuşu devri bırakıldı (Windows Ekran Alıntısı kısayolu açık)")
	}
}

func setSnippingPrintScreenEnabled(enabled bool) error {
	key, _, err := registry.CreateKey(registry.CURRENT_USER, snippingRegKey, registry.SET_VALUE|registry.QUERY_VALUE)
	if err != nil {
		return err
	}
	defer key.Close()

	value := uint32(0)
	if enabled {
		value = 1
	}
	if err := key.SetDWordValue(snippingRegValue, value); err != nil {
		return err
	}
	notifyKeyboardSettingsChanged()
	return nil
}

func notifyKeyboardSettingsChanged() {
	param, err := syscall.UTF16PtrFromString(snippingRegKey)
	if err != nil {
		return
	}
	// HWND_BROADCAST = 0xFFFF, WM_SETTINGCHANGE = 0x001A
	procSendNotifyMessageW.Call(0xFFFF, 0x001A, 0, uintptr(unsafe.Pointer(param)))
}
