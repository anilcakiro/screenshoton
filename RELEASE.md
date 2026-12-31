# Sürüm ve Güncelleme Rehberi

## Güvenlik modeli

Uygulama bir güncellemeyi yalnızca aşağıdaki zincirin tamamı doğrulanırsa kurar:

1. GitHub Releases (`anilcakiro/screenshoton`) en son sürümü HTTPS üzerinden döner ve sürüm mevcut sürümden yenidir.
2. Release'te `ScreenshotOn-Update-windows-amd64.exe`, `SHA256SUMS` ve `SHA256SUMS.sig` birlikte bulunmalıdır. Biri eksikse güncelleme hiç teklif edilmez; doğrulama atlanmaz.
3. `SHA256SUMS.sig` (64 baytlık Ed25519 imzası), uygulamanın içine gömülü açık anahtarla (`src-tauri/src/updater.rs` → `UPDATE_PUBLIC_KEY_HEX`) doğrulanır. İmza, `SHA256SUMS` dosyasının birebir baytlarını kapsar.
4. Exe indirilirken SHA-256'sı akış içinde hesaplanır ve imzalı manifestteki kayıtla sabit zamanlı olarak karşılaştırılır. Uyuşmazsa dosya silinir.
5. Kurulumdan hemen önce ve ayrıca `--apply-update` yardımcı sürecinde dosya, yanındaki imzalı manifestle yeniden doğrulanır; ancak bundan sonra exe değiştirilir (eski sürüm `.old` olarak yedeklenir, hata olursa geri alınır).

Sabitlenmiş açık anahtar:

```text
31de78160c7f4d4e853cc4ea6f5a0c683d6e6f938ffcd66f6d03207c053d9fec
```

Özel anahtar depo dışında tutulur (bu makinede:
`C:\Users\anilc\.config\screenshoton\release-ed25519.key`). Yedeğini alın ve asla
commit etmeyin: kaybolursa mevcut kurulumlar başka bir anahtarla imzalanan
sürümleri kabul etmez.

## Release adımları

1. Sürümü tek yerde artırın: `src-tauri/tauri.conf.json` → `version`
   (`updater::APP_VERSION` build sırasında `build.rs` ile buradan okunur).
2. Frontend'i derleyin (`screenshoton\frontend` klasöründe): `npm run build`
3. Release exe'sini derleyin (`src-tauri` klasöründe): `cargo build --release`
   (çıktı ortak hedef klasörde: `D:\RustApps\screenshoton\target\release\screenshoton.exe`).
   Installer'ı (`ScreenshotOn-Setup.exe`) hazırlayın.
4. Release klasörüne iki dosyayı şu adlarla koyun:
   - `ScreenshotOn-Setup.exe`
   - `ScreenshotOn-Update-windows-amd64.exe`
5. Manifesti imzalayın (`src-tauri` klasöründe):

   ```powershell
   cargo run --example sign_release -- sign <özel-anahtar-yolu> `
     <release-klasörü>\ScreenshotOn-Setup.exe `
     <release-klasörü>\ScreenshotOn-Update-windows-amd64.exe
   ```

   Bu komut aynı klasöre `SHA256SUMS` ve `SHA256SUMS.sig` dosyalarını yazar.
6. Doğrulayın:

   ```powershell
   cargo run --example sign_release -- verify `
     31de78160c7f4d4e853cc4ea6f5a0c683d6e6f938ffcd66f6d03207c053d9fec <release-klasörü>
   ```

7. GitHub'da taslak release oluşturun (tag örn. `1.0.5`), dört dosyayı birlikte
   yükleyin ve ancak hepsi yüklendikten sonra yayınlayın:
   - `ScreenshotOn-Setup.exe`
   - `ScreenshotOn-Update-windows-amd64.exe`
   - `SHA256SUMS`
   - `SHA256SUMS.sig`

## Notlar

- `SHA256SUMS.sig` yüklenmeden release yayınlanırsa 1.0.5 ve sonrası istemciler
  güncellemeyi teklif etmez ve hata gösterir. 1.0.4'teki eski Wails istemcileri
  yalnızca `SHA256SUMS` dosyasına baktığı için dört dosyayı birlikte yayınlamak
  önemlidir.
- `SHA256SUMS.sig` içeriği, `sign_release` örneğinin yazdığı gibi küçük harf hex
  metindir (128 karakter); uygulama ayrıca ham 64 baytlık imzayı da kabul eder.
- Tag'deki `v` öneki isteğe bağlıdır (`1.0.5` veya `v1.0.5`).
- `src-tauri/Cargo.toml` içindeki paket sürümü (`0.1.0`) Ruststudio şablonu gereği
  sabit kalır; uygulama sürümünün tek kaynağı `src-tauri/tauri.conf.json` içindeki
  `version` alanıdır (`build.rs` bunu `updater::APP_VERSION`'a aktarır).
