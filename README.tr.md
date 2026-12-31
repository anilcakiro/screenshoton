https://github.com/user-attachments/assets/786a94a4-5b5e-4c4d-bfc2-7d341b138c13

# ScreenshotOn

Windows için hafif, hızlı ve bir ekran görüntüsü aracı.

Tek bir genel kısayol ile ekranın herhangi bir bölgesini yakalayın; kayıpsız PNG olarak panoya kopyalayın veya kaydedin, isteğe bağlı olarak çizim araçlarıyla işaretleyin.

[🇬🇧 English](README.md) · [Gizlilik Politikası](PRIVACY.md)

![Platform](https://img.shields.io/badge/platform-Windows-0078D4)
![Rust](https://img.shields.io/badge/Rust-000000?logo=rust&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri-2-FFC131?logo=tauri&logoColor=white)
![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=white)
![License](https://img.shields.io/badge/license-MIT-green)

---

## Yetenekler

### Yakalama
- Windows Graphics Capture ile hızlı tam ekran yakalama, GDI yedeğiyle
- Tam ekran overlay üzerinde serbest biçimli bölge seçimi
- Canlı boyut göstergesi ve 8 yönlü yeniden boyutlandırma
- DPI ölçeklemesi yüksek ortamlarda tutarlı davranış
- Kayıpsız PNG çıktısı — önizleme ve dışa aktarımda kalite kaybı yok

### Çizim ve Anotasyon
- Beş araç: kalem, ok, dikdörtgen, elips ve otomatik numaralı pin
- Yedi renk, geri alma ve toplu temizleme
- Anotasyonlar seçim bölgesiyle birlikte panoya veya dosyaya aktarılır
- Geçmişteki görüntüleri düzenleyicide yeniden açma

### Geçmiş
- Yakalamalar otomatik olarak geçmişe eklenir
- Küçük resim görünümü, tarih bazlı gruplama ve lightbox önizleme
- Tek tek veya toplu silme, geçmişten yeniden kopyalama veya düzenleme

### Paylaşım
- Tek tıkla panoya kopyalama veya PNG olarak kaydetme
- Seçim sonrası davranış otomatik tetiklenebilir

### Platform
- Genel kısayol (varsayılan `PrintScreen`)
- Windows ile otomatik başlatma ve sistem tepsisi
- İmzalı checksum'larla doğrulanan uygulama içi güncelleme
- Türkçe ve İngilizce arayüz; açık, koyu ve sistem temaları

---

## Ayarlanabilir Özellikler

| Ayar | Açıklama |
|---|---|
| Genel kısayol | Varsayılan `PrintScreen` — overlay'i açar; tüm kısayollar yeniden atanabilir |
| Overlay kısayolları | Kopyala, kaydet, yeniden seç ve iptal tuşları özelleştirilebilir |
| Seçim sonrası davranış | Manuel, Kopyala veya Kaydet |
| Kopyalananları geçmişe ekle | Panoya kopyalanan görüntüleri geçmiş galerisinde göster; kapalıyken yalnızca kaydedilen dosyalar listelenir |
| Kayıt klasörü | Yerel dizin seçici ile değiştirilebilir (varsayılan: `Pictures\ScreenshotOn`) |
| Otomatik Kaydet | Kopyalanan resimler ayrıca kayıt klasörüne yazılır |
| Tema | Açık, koyu veya Windows sistem temasını takip etme |
| Dil | Türkçe veya İngilizce — PC diline göre otomatik algılama |
| Windows ile başlat | Oturum açılışında otomatik çalıştırma |
| Overlay'i önceden hazırla | Açılıştan ~10 sn sonra overlay penceresini gizlice belleğe alır; ilk ekran görüntüsü neredeyse anında açılır.<br>• **Kapalı** (varsayılan): overlay ilk kullanımda oluşturulur, RAM harcamaz<br>• **Açık**: ek RAM karşılığında anında açılış |
| PrintScreen tuşunu devral | Windows'un PrintScreen kısayolunu (Ekran Alıntısı Aracı) kapatır; tuş yalnızca ScreenshotOn'u açar (varsayılan: açık) |

---

## Sistem Gereksinimleri

- Windows 10/11 (x64)
- Microsoft Edge WebView2 Runtime (Windows 11'de yerleşik)

## Kurulum

1. [GitHub Releases](https://github.com/anilcakiro/screenshoton/releases/latest) sayfasından `ScreenshotOn-Setup.exe` dosyasını indirin.
2. Yürütülebilir dosyayı çalıştırın — kurulum yönetici izni gerektirmeden kullanıcı bazlı olarak `%LOCALAPPDATA%\ScreenshotOn` altına yapılır.
3. `PrintScreen` tuşuna basarak overlay'i başlatın, bölgeyi seçin ve kopyalayın.

## Teknoloji

| Katman | Teknoloji |
| --- | --- |
| Backend | Rust, [Tauri 2](https://tauri.app), Windows Graphics Capture, Win32 API'leri |
| Frontend | React 19, TypeScript, Tailwind CSS 4 |
| Paket | Tauri NSIS installer (kullanıcı bazlı, UAC yok) |
| Güncelleme | Ed25519 imzalı SHA-256 manifestle GitHub Releases |

## Başlarken

### Gereksinimler

- [Rust](https://rustup.rs) (stable MSVC toolchain)
- [Node.js](https://nodejs.org/) 20.19+ veya 22.12+
- Microsoft Edge WebView2 Runtime
- Tauri CLI 2 (aşağıda `npx` ile çalıştırılır)

### Geliştirme

```sh
cd frontend
npm install
cd ../src-tauri
cargo run
```

Debug derlemeleri, Vite geliştirme sunucusu çalışmıyorsa `http://localhost:5173` üzerinde otomatik olarak başlatır. Dashboard canlı arayüzü geliştirme sunucusundan yükler.

### Production Build

Önce frontend'i derleyin; böylece çıktısı çalıştırılabilir dosyanın içine gömülür:

```sh
cd frontend
npm run build
cd ../src-tauri
cargo build --release
```

Çalıştırılabilir dosya Cargo'nun hedef klasörüne yazılır (standart yerel derlemede `target/release/screenshoton.exe`).

### Installer

Depo kökünden, frontend'i derledikten sonra:

```sh
npx @tauri-apps/cli@2.13.1 build --bundles nsis
```

Kullanıcı bazlı NSIS installer'ı Cargo'nun `release/bundle/nsis/` klasörüne üretir; yönetici izni olmadan `%LOCALAPPDATA%\ScreenshotOn` altına kurulur.

## Proje Yapısı

```
├── frontend/                 # React + TypeScript arayüzü
│   ├── src/
│   │   ├── pages/            # Home, Overlay, Selection, Editor, Settings, KeyboardShortcuts
│   │   ├── stores/           # UI ve geçmiş durumu
│   │   ├── i18n/             # tr.json / en.json çevirileri
│   │   └── lib/              # Tauri komut bağlantıları
│   └── dist/                 # Production frontend çıktısı (uygulamaya gömülür)
├── src-tauri/                # Rust backend ve Tauri yapılandırması
│   ├── src/                  # Yakalama, overlay, geçmiş, ayarlar, kısayollar, updater
│   ├── examples/             # Release imzalama / doğrulama aracı
│   ├── capabilities/         # Tauri izinleri
│   └── tauri.conf.json       # Uygulama bilgisi, sürüm, pencere ayarları
├── PRIVACY.md                # Gizlilik politikası
└── RELEASE.md                # Sürüm ve güncelleme imzalama rehberi
```

## Sürümler & Güncellemeler

Her sürüm şu asset'leri içerir:

| Asset | Amaç |
| --- | --- |
| `ScreenshotOn-Setup.exe` | NSIS installer — ilk kurulum için |
| `ScreenshotOn-Update-windows-amd64.exe` | Düz binary — uygulama içi updater bunu kullanır |
| `SHA256SUMS` | Sürüm çalıştırılabilir dosyalarının SHA-256 checksum'ları |
| `SHA256SUMS.sig` | `SHA256SUMS` üzerindeki Ed25519 imzası |

Uygulama içi updater en son GitHub sürümünü kontrol eder; yalnızca sürüm daha yeniyse ve imzalı checksum manifesti ile çalıştırılabilir dosya uygulamaya gömülü açık anahtarla doğrulanırsa güncelleme önerir. İmza dosyası bulunmayan bir sürüm güncelleme olarak önerilmez.

Uygulama sürümü tek yerde, `src-tauri/tauri.conf.json` içindeki `version` alanında tutulur. Tag'lemeden önce buradan yükseltin.

## Gizlilik

ScreenshotOn ekran görüntülerini, ayarlarını ve geçmişini bilgisayarınızda saklar. Telemetri, analitik veya reklam içermez ve yakalamalarınızı iletmez. Ağ erişimi yalnızca bir güncellemeyi kontrol ettiğinizde veya kurduğunuzda GitHub Releases ile sınırlıdır. Ayrıntılar için [PRIVACY.md](PRIVACY.md) dosyasına bakın.

## Lisans

[MIT](LICENSE) © 2026 anilcakiro
