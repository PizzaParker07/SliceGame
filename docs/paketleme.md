# Paketleme

Paketleri GitHub Actions yapar: `.github/workflows/paket.yml`. Depo herkese açık olduğu için dakikalar ücretsizdir, günlükleri ve artifact'ları herkes görür. Koşular uzun sürdüğü için iş yalnız `claude/slice-paket` dalına gönderilen son commit'in iletisi isteyince çalışır:

| İletide | Ne çalışır |
|---|---|
| `[paket]` | Windows paketi |
| `[paket mac]` | Windows ve iki Mac paketi |
| `[paket kisa]` | bütün paketler; uzun Rust ve geçiş denemeleri olmadan |
| `[paket silicon]` | Yalnız Apple Silicon paketi, kısa açılış denemesiyle |
| `[paket capraz]` | Linux'ta derlenen Apple Silicon paketi, gerçek Mac'te açılır; `[paket mac]` bunu da yapar |
| `[rust mac]` | Apple Silicon'da gerçek Rust sunucusu, Wine ile (`rust-mac.yml`) |
| `[rust windows]` | Windows'ta gerçek Rust sunucusu, uzun hâliyle (aynı dosya) |
| `[gecis]` | 0.4.0'ın gerçek kurulumundan yeni sürüme geçiş, Windows ve Mac (aynı dosya) |
| `[tarayici]` | Uygulamanın içindeki eklenti sitesi, gerçek Mac ve Windows penceresinde (`tarayici.yml`) |
| `[test]` | Uzun testler, Windows'ta |
| `[test mac]` | Uzun testler, Windows'ta ve iki Mac'te |

İkisi birlikte yazılabilir. Yeni istek aynı türden süreni iptal eder; paket ve test istekleri birbirini iptal etmez. Paketler çalışmanın (run) sayfasındaki "Artifacts" bölümünde 7 gün durur; indirmek için GitHub hesabıyla giriş yapmak yeter.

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

### Windows deneme paketini Linux'ta yapmak

`tools/paket/win-linux/BENIOKU.md`. Gerçek Windows'ta denenmeden yapıldığı için adında "deneme" yazar; asıl paket Actions'ta yapılır.

## Duman denemesi

`tools/paket/duman.py` paketten çıkan uygulamayı boş bir veri klasörüyle açar. Uygulamanın kendi servisini başlattığını, sürüm listesinin geldiğini, pencerenin yaşadığını ve arayüz kapanınca servisin sürdüğünü denetler. Minecraft sunucusu kurmaz: EULA'yı yalnızca kullanıcı onaylar.

```bash
python3 tools/paket/duman.py target/release/slicegame goruntu.png
```

`tools/paket/gecis.py`, eski servis çalışırken açılan yeni uygulamanın onun yerine geçtiğini dener. Actions bunu Windows'ta ve Apple Silicon Mac'te 0.4.0 ve 0.5.0 ile, sunucu kapalıyken ve açıkken yapar; o sunucu bizim `fake_paper`'ımızdır, içinde Minecraft yoktur.

`tools/paket/gecis_rust.py`, 0.4.0'ın servisine gerçek bir Rust sunucusu kurdurur, oynanmış gibi doldurur (dünya, yetkili, ayarlar, wipe takvimi, yeniden başlatma planı, Carbon ve eklenti, yedek) ve yanına bir Paper sunucusu koyar (EULA onaylanmaz, açılmaz). Yeni sürüm yerine geçince bütün dosyaların bire bir durduğunu, plan ve ayarların taşındığını, aynı dünyanın açıldığını ve eski yedeğe dönülebildiğini görür. Burada GitHub kapalıysa `--carbonsuz`.

`tools/paket/rust_deneme.py`, Rust sunucusunu Steam'den gerçekten indirip açar: boşluklu ve Türkçe yolda `Bundles` bağı, harita karosu, `say`, kaydederek kapanış, kapalıyken yedek, geri dönüş ve dönülen dünyanın açılışı; sonra birine Carbon kurulu iki sunucu birlikte (ayrı dünyalar, "yalnız bu bilgisayar" portu). ~7 GB disk ister. Actions'ta Windows paketiyle ve kısa hâli `[rust mac]` ile çalışır.

`tools/paket/icerik.py`, pakette yalnız beklenen dosyalar olduğunu ve programlara gömülü her resim ile sesin depodan geldiğini denetler. Oyunun dosyası pakete giremez.

`tools/paket/tohum.py`, tohumu yazılı bir Paper sunucusunu yalnız kurar ve hiç açılmadan tohum haritasının geldiğini dener. EULA onaylanmaz.

`tools/paket/tarayici.py`, eklenti sitesini paketteki programın gerçek penceresinde dener: arama, `.exe` engeli, gizlenip geri gelme, oturum silme, `.cs` ve onay kartı; Windows'ta bir de WebView2 yokmuş gibi. `[paket]` koşusunda paketle, `[tarayici]` ile hata ayıklama derlemesiyle çalışır.

0.5.1'de denenen (31 Aralık 2026, gerçek Mac ve Windows Server 2025): eklenti sitesi dört pakette de; WebView2 yokmuş gibi (yükleyicinin ortam değişkeniyle); 0.4.0 ve 0.5.0'dan geçiş Windows ve Apple Silicon'da, sunucu açık ve kapalı; insan gövdeli oyuncular Metal ve DX12'de. 50 kişiyle kare süresi (960×600, sanal Mac): Apple Silicon 9 ms, Intel 28–31 ms; Windows'ta ekran kartı olmadığından ölçü sayılmaz. macOS'un yerel ağ izni sorusu, uygulama Finder'dan açılmış gibi çalışıp gerçek site gösterirken çıkmadı. Denenmeyen: WebView2'si gerçekten olmayan Windows, %150 ölçek, Windows 10, Intel Mac'te geçiş.

## Lisanslar

`tools/paket/lisanslar.py <hedef> target/LISANSLAR.txt`, o hedefte programlara derlenen crate'lerin, tohum haritasının (cubiomes), simgelerin ve yazı tiplerinin lisans metinlerini toplar; paket bu dosyayı içerir (Mac'te `Contents/Resources`). İzin verilen listede olmayan lisans (GPL, AGPL, bilinmeyen) derlemeyi düşürür. Metnini paketine koymamış crate'ler için lisansın bilinen metni, yazarlarının adıyla yazılır. Windows paketindeki WebView2 yükleyicisi Microsoft'undur; BSD metni (`WEBVIEW2-LISANS.txt`, NuGet paketinden) eklenir.

## Simge

`tools/paket/simge.py` çizer, çıktıları `tools/paket/simge/` içindedir. Windows'ta `crates/slice-app/build.rs` onu `.exe`'ye gömer (yalnızca msvc hedefi).

`tools/paket/araci.py` canlı bağlantı aracısını (`crates/slice-service/agent/`) dener: `kaynak` depodaki jar'ın yanındaki kaynaktan çıktığını, `yol` ise veri klasörü `Şükrü` gibi bir yerdeyken Java'nın ve aracının açıldığını denetler (servisi açıp onun kullandığı yola bakar). İkisi de Minecraft'ı açmaz ve indirmez.

## Yapılmayanlar

Apple ve Windows imzası, Apple onayı (notarization), kurulum sihirbazı ve kendiliğinden güncelleme yok. İmzalar ücretli hesap ister.
