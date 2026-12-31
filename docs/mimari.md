# Mimari

```
slice-app (GPUI arayüzü)  ⇄  slice-service (arka plan servisi)  →  oyun sunucusu süreci
                 slice-proto                 └ slice-mcmap (dünya dosyası → harita karosu)
```

| Crate | Görevi | Bilmediği |
|---|---|---|
| `slice-proto` | İki tarafın ortak türleri | Ağ, dosya, arayüz |
| `slice-service` | Kurar, başlatır, izler, API sunar | Arayüz |
| `slice-mcmap` | Minecraft dünya dosyasından karo çizer | Ağ, süreç |
| `slice-rustmap` | Rust oyununun `.map` dosyasından karo çizer | Ağ, süreç |
| `slice-app` | Ekran | Süreç, dünya dosyası |

## Kurallar

- Arayüz kapanınca oyun sunucusu çalışmaya devam eder. Servis ayrı bir süreçtir; çalışmıyorsa arayüz, kendi yanındaki `slice-service` dosyasını başlatır.
- Servis yalnızca `127.0.0.1` dinler. İlk ileti `Hello` ve veri klasöründeki `token` dosyasının içeriğidir; yanlışsa bağlantı kapanır. Tarayıcıdan gelen (`Origin` başlıklı) bağlantı reddedilir.
- Veri klasörü: `SLICEGAME_HOME`, yoksa Windows'ta `%LOCALAPPDATA%\SliceGame`, macOS'ta `~/Library/Application Support/SliceGame`, Linux'ta `~/.local/share/slicegame`. Sunucular `servers/<id>/` altındadır. Seçilen port ve sürüm `service.json` içine yazılır.
- Minecraft EULA'sını hiçbir kod kullanıcının yerine onaylamaz. `eula.txt` yalnızca `AcceptEula` iletisiyle yazılır.
- İndirilen dosyanın özeti (hash) kaynağın verdiğiyle karşılaştırılır; tutmazsa dosya silinir.
- Rust sunucularının oyun dosyaları tek kopyadır (`rust/`), sunucunun klasöründe yalnızca oraya giden bir bağ durur (bkz. docs/rust.md).
- Mac'te Rust sunucusu Wine ile açılır. Wine bizim pakete girmez, kullanıcı kurunca `wine/` altına iner (bkz. docs/rust.md, "Mac").
- Bilinmeyen değer `None` olur, uydurulmaz.
- `slice-proto` değişikliği iki tarafı da etkiler: önce ana sohbette konuşulur.

## Windows'ta düz yol

Kullanıcı klasörü `Şükrü` olabilir. 31 Aralık 2026'da gerçek Windows'ta (Server 2025, kod sayfası 1252) denendi:

| Klasör adı | Java 8, 11, 17, 21, 25 | SteamCMD |
|---|---|---|
| `Şükrü` (`ş` kod sayfasında yok) | hiçbiri açılmıyor: `could not find java.dll` | açılmıyor, oyunu da başka klasöre kuruyor |
| `Gökçe` (harfleri kod sayfasında var) | açılıyor | açılmıyor (Wine'da görüldü) |

Türkçe Windows'un kod sayfasında (1254) `ş` vardır; orada Java'nın `Gökçe` gibi davranması beklenir, denenmedi. Çözüm tek yerdedir (`straight.rs`): yolda İngilizce olmayan harf varsa servis, veri klasörüne `%ProgramData%\SliceGame-<rastgele>\ev` kavşağından ulaşır ve her programı o yoldan çalıştırır. Dosyalar yerinde kalır; kavşağın yolu veri klasöründeki `slice-yol.txt` içindedir ve her açılışta aynısı kullanılır. Klasör başka kullanıcılara kapatılır, yoksa kavşağı çevirip bize kendi programlarını çalıştırtabilirlerdi. Kavşak kurulamazsa özgün yolla devam edilir. Arayüz özgün yolu kullanır, ikisi aynı dosyalardır.

## Harita karoları

Zoom 0'da bir karo 128×128 bloktur ve blok başına 4 piksel ile 512×512 PNG'dir. Her zoom adımında karo iki kat alanı kaplar, boyutu aynı kalır. `x` ve `z`, blok konumunun karo genişliğine tabana yuvarlanarak bölünmesidir.

Karo isteği `Authorization: Bearer <token>` başlığı taşır; yoksa 401 döner.

Minecraft 26.x dünya klasörü: `world/dimensions/minecraft/{overworld,the_nether,the_end}/region/r.<x>.<z>.mca` (gerçek Paper 26.3 ile görüldü). Eski sürümlerin düzeni farklıdır.

## Yedekler

- Yeri `<veri klasörü>/backups/<sunucu kimliği>/`, yani sunucu klasörünün dışı. Sunucu silinince durur; yeni sunucu, yedeği duran bir kimliği almaz.
- İçinde dünya, ayarlar ve eklentiler vardır. Yeniden indirilebilen (jar, kütüphane) ve üretilebilen (harita önbelleği, günlük) dosyalar yoktur.
- Açık sunucuda `save-off`, `save-all flush`, kopya, `save-on` sırası izlenir. Ne olursa olsun `save-on` geri gelir.
- Yarım kalan yedek listede görünmez. Geri dönüş önce yana açılır ve doğrulanır, sonra yer değiştirir; yarıda kesilirse eski dünya yerinde kalır.
- Resim, yedek anındaki haritadan çizilir ve yedekle birlikte saklanır.

## Minecraft'ta oyuncu bilgisi

İlk sürümde eklenti gerekmez: konum, can, açlık ve seviye sunucunun kendi komutlarıyla (`data get entity`) okunur.
