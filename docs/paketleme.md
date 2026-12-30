# Paketleme

Paketleri GitHub Actions yapar: `.github/workflows/paket.yml`. Depo gizli olduğu için dakikalar kotadan düşer; bu yüzden yalnız `claude/slice-paket` dalına gönderilen son commit'in iletisi isteyince çalışır:

| İletide | Ne çalışır |
|---|---|
| `[paket]` | Windows paketi |
| `[paket mac]` | Windows ve iki Mac paketi |
| `[paket silicon]` | Yalnız Apple Silicon paketi, kısa açılış denemesiyle |
| `[rust mac]` | Apple Silicon'da gerçek Rust sunucusu, Wine ile (`rust-mac.yml`) |
| `[test]` | Uzun testler, Windows'ta |
| `[test mac]` | Uzun testler, Windows'ta ve iki Mac'te |

İkisi birlikte yazılabilir. Yeni istek süreni iptal eder. Paketler çalışmanın (run) sayfasındaki "Artifacts" bölümünde 7 gün durur; indirmek depoya erişim ister.

| Paket | Kime |
|---|---|
| `SliceGame-<sürüm>-mac-apple-silicon` | M1 ve sonrası Mac, macOS 12+ |
| `SliceGame-<sürüm>-mac-intel` | Intel Mac, macOS 12+ |
| `SliceGame-<sürüm>-windows-x64` | Windows 10 ve 11 |

`goruntu-*` artifact'ları duman denemesinin ekran görüntüleridir.

## Mac'te açmak

Uygulama Apple'a kayıtlı bir geliştirici adıyla imzalı değildir, bu yüzden Mac ilk açılışta durdurur. Bir kez izin vermek yeter:

1. Zip'i aç, `SliceGame.app` dosyasını **Uygulamalar** klasörüne taşı. İndirilenler'den açma: Mac onu geçici bir yerden çalıştırır.
2. Çift tıkla, çıkan uyarıyı kapat.
3. **Sistem Ayarları > Gizlilik ve Güvenlik** sayfasının altında SliceGame için **Yine de Aç** düğmesine bas.

macOS 14 ve öncesinde kısa yol: sağ tık > **Aç** > **Aç**.

"Hasarlı" derse Terminal'de:

```bash
xattr -dr com.apple.quarantine /Applications/SliceGame.app
```

Sunucular ve yedekler `~/Library/Application Support/SliceGame` içindedir; uygulamayı silmek onları silmez.

Rust oyununun Mac sunucusu yoktur. Uygulama, izin verilirse Wine'ı indirip Windows sunucusunu onunla açar; deneyseldir (bkz. `docs/rust.md`, "Mac"). Minecraft sunucuları olağan çalışır.

Apple Silicon'da Minecraft 1.16.5 ve öncesi Java 8, 1.17 ise Java 16 ister. Bunların Apple Silicon sürümü yoktur, Intel sürümü Rosetta ile çalışır: `softwareupdate --install-rosetta`

## Windows'ta açmak

1. Zip'in tamamını bir klasöre çıkar; iki `.exe` yan yana durmalıdır.
2. `slicegame.exe` dosyasını aç. SmartScreen "Bilgisayarınızı korudu" derse **Ek bilgi > Yine de çalıştır**.

## Elle derlemek

Mac (Xcode gerekir, Metal çizim kodları onunla derlenir):

```bash
cargo build --release -p slice-app -p slice-service
```

```bash
python3 tools/paket/lisanslar.py "$(rustc -vV | sed -n 's/^host: //p')" target/LISANSLAR.txt
```

```bash
tools/paket/mac.sh target/release SliceGame-mac
```

Xcode 26 Metal derleyicisini ayrı indirir: `xcodebuild -downloadComponent MetalToolchain`

Mac olmadan, Linux'ta: `tools/paket/mac-linux/BENIOKU.md`.

Windows (Visual Studio Build Tools ve Windows SDK):

```bash
cargo build --release -p slice-app -p slice-service
```

`.cargo/config.toml`, Linux'tan derlenebilsin diye depodaki hazır çizim kodlarını seçer. Actions bu ayarı kaldırıp kodları kendi `fxc`'siyle derler, sonra `tools/paket/denetle.py` ile her birinin `.exe` içinde olduğuna ve temiz bir Windows'ta bulunmayan DLL istenmediğine bakar. Visual C++ kitaplığı programın içindedir; 3B görünüm Windows'la gelen `d3dcompiler_47.dll`'i kullanır.

### Windows paketini Linux'ta yapmak (araştırma, paket yapılmıyor)

30 Aralık 2026'da denendi, 0.2.0:

- **DirectX çizim kodları engel değil.** `tools/windows/shaders` içindeki 16 dosya, Actions'taki Windows makinesinin 0.1.2 için kendi `fxc`'siyle derledikleriyle bayt bayt aynı. GPUI sürümü değişince yenilenmeleri gerekir; eskisi derlemede hata vermez, bu yüzden denetim şarttır.
- **MinGW ile derleniyor:** `apt install gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64`, sonra `cargo build --release --target x86_64-pc-windows-gnu -p slice-app -p slice-service`. Microsoft'un aracı ya da SDK'sı gerekmez. 16 kod programın içinde, yalnız Windows'un kendi DLL'leri isteniyor.
- **Eksikler:** Simge ve sürüm bilgisi yalnız msvc'de gömülüyor (`crates/slice-app/build.rs`); MinGW'nin `windres`'i ile eklenebilir. `denetle.py` msvc'nin klasör düzenini bekliyor.
- **Sınama:** Servis Wine 9'da açıldı. Pencere Wine'da açılamıyor, ama gerçek Windows'ta çalışan 0.1.2 de açılamıyor: Wine'da `icuuc.dll` ve Direct Manipulation yok. `GPUI_DISABLE_DIRECT_COMPOSITION=1` ile DirectX çizicisi kuruldu. **Gerçek Windows'ta hiç denenmedi**; Linux'ta pencere sınanamadığı için böyle bir paket ilk kez kullanıcının bilgisayarında açılmış olur.

## Duman denemesi

`tools/paket/duman.py` paketten çıkan uygulamayı boş bir veri klasörüyle açar. Uygulamanın kendi servisini başlattığını, sürüm listesinin geldiğini, pencerenin yaşadığını ve arayüz kapanınca servisin sürdüğünü denetler. Minecraft sunucusu kurmaz: EULA'yı yalnızca kullanıcı onaylar.

```bash
python3 tools/paket/duman.py target/release/slicegame goruntu.png
```

`tools/paket/gecis.py`, eski servis çalışırken açılan yeni uygulamanın onun yerine geçtiğini dener. Actions bunu Windows'ta bir önceki sürümle, sunucu kapalıyken ve açıkken yapar; o sunucu bizim `fake_paper`'ımızdır, içinde Minecraft yoktur.

`tools/paket/rust_deneme.py`, Rust sunucusunu Steam'den gerçekten indirip açar: boşluklu ve Türkçe yolda `Bundles` bağı, harita karosu, `say`, kaydederek kapanış, kapalıyken yedek, geri dönüş ve dönülen dünyanın açılışı; sonra birine Carbon kurulu iki sunucu birlikte (ayrı dünyalar, "yalnız bu bilgisayar" portu). ~7 GB disk ister. Actions'ta yalnız Windows paketiyle çalışır; paket ondan önce yüklenir.

`tools/paket/icerik.py`, pakette yalnız beklenen dosyalar olduğunu ve programlara gömülü her resim ile sesin depodan geldiğini denetler. Oyunun dosyası pakete giremez.

`tools/paket/tohum.py`, tohumu yazılı bir Paper sunucusunu yalnız kurar ve hiç açılmadan tohum haritasının geldiğini dener. EULA onaylanmaz.

## Lisanslar

`tools/paket/lisanslar.py <hedef> target/LISANSLAR.txt`, o hedefte programlara derlenen crate'lerin, tohum haritasının (cubiomes), simgelerin ve yazı tiplerinin lisans metinlerini toplar; paket bu dosyayı içerir (Mac'te `Contents/Resources`). İzin verilen listede olmayan lisans (GPL, AGPL, bilinmeyen) derlemeyi düşürür. Metnini paketine koymamış crate'ler için lisansın bilinen metni, yazarlarının adıyla yazılır.

## Simge

`tools/paket/simge.py` çizer, çıktıları `tools/paket/simge/` içindedir. Windows'ta `crates/slice-app/build.rs` onu `.exe`'ye gömer (yalnızca msvc hedefi).

## Yapılmayanlar

Apple ve Windows imzası, Apple onayı (notarization), kurulum sihirbazı ve kendiliğinden güncelleme yok. İmzalar ücretli hesap ister.
