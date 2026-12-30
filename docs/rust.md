# Rust oyunu

30 Aralık 2026'da gerçek sunucuyla (Steam 258550, sürüm 2638, Linux, 1500 metre, tohum 12345) denendi.
Yanıtların aslı: `crates/slice-service/tests/veri-rust/*.jsonl`. Burada yazmayan bir şey varsayılmaz, denenir.

## Kurulum

- SteamCMD, `+force_install_dir <klasör> +login anonymous +app_update 258550 validate +quit`. İndirme 1,4 GB, disk 5,3 GB. Hesap gerekmez. SteamCMD Valve'ın adresinden iner, pakete konmaz. Linux'ta 32 bit kütüphane ister (`lib32gcc-s1`).
- Windows ve Linux'ta var. **Mac'te yok** (Steam'deki Mac deposu boş): Mac'te kurulum başlamadan açıkça söylenir.
- Dosyalar bütün Rust sunucularında aynıdır; bir kez iner. Sunucunun kendi verisi `server/<identity>/` altındadır.
- Facepunch 12 GB boş bellek önerir. 1500 metrelik boş dünya 2,6 GB tuttu; ilk açılış ~100 sn, dünya kayıtlıyken 22 sn.

### Ortak dosyalar

Oyun `<veri klasörü>/rust/` altında tek kopyadır, SteamCMD `<veri klasörü>/steam/` altındadır. Sunucu `servers/<id>/` klasöründe çalışır (çalışma dizini orası, program ortak klasördeki `RustDedicated`), verisi `servers/<id>/server/dunya/` altına düşer.

Denenen yollar:

| Yol | Sonuç |
|---|---|
| Çalışma dizini sunucunun klasörü, bağ yok | Açılmıyor: `Bundles/Bundles` çalışma dizininde aranıyor |
| **Aynısı, klasörde yalnızca `Bundles` bağı** | **Çalışıyor, seçilen bu.** Kayıt, harita, `server.backup` hep sunucunun klasöründe |
| Ortak klasörde çalış, `+server.identity ../../servers/<id>` | Açılıyor ama `server.backup` yedeği ortak klasörde yanlış yere yazıyor |

- Bağ Linux'ta sembolik bağ, Windows'ta klasör kavşağıdır (`mklink /J`, yönetici izni istemez). Her açılışta denetlenir; veri klasörü taşındıysa yenilenir. Sunucu silinince yalnızca bağ kalkar.
- Windows sürümü Wine 9'da bu düzenle `Server startup complete` satırına kadar açıldı. Kavşağı Wine kuramadığı için o denemede sembolik bağ kullanıldı: **kavşak gerçek Windows'ta denenmedi.** exFAT diskte kavşak kurulamaz, hata söylenir.

### SteamCMD'nin söyledikleri

- İlk çalıştırmada kendini günceller (~90 MB). Boruya bağlıyken o satırlar toptan gelir, ilerleme görünmez; oyunun kendi ilerlemesi iki saniyede bir gelir.
- `Update state (0x61) downloading, progress: 44.61 (a / b)` indirme, `0x81` doğrulama. Sonunda `Success! App '258550' fully installed.`
- Dolu diskte `Error! App '258550' state is 0x202 after update job.` ve çıkış kodu 8 (300 MB'lık diskte denendi). `0x602` indirme yarıda kesilince geldiği bildirilen koddur, biz üretemedik.
- Ağ yokken vazgeçmez, sonsuza dek `Retrying...` yazar; üç dakika ilerlemezse biz kapatırız.
- Kurulumun bittiği `steamapps/appmanifest_258550.acf` içindeki `StateFlags` 4 ile anlaşılır. Yarıda kesilen indirme kaldığı yerden sürer.
- Valve SteamCMD paketleri için özet yayımlamıyor; yalnızca HTTPS'e güvenilir.

## Açılış

- `-batchmode -nographics` ile harita resmi de çıkar.
- `+server.autouploadmap false +server.autouploadmapimages false`: açık bırakılırsa sunucu haritayı Facepunch'a yüklemeye çalışır, yükleyemezse açılış dakikalarca durur (9 deneme görüldü). Veri dışarı gitmesin diye de kapalı tutulur.
- Hazır olduğunu `Server startup complete` satırı söyler. Aşamalar günlükte `[3.3s] Terrain Erosion` biçimindedir.
- `+rcon.ip 127.0.0.1` işe yarar: RCON yalnızca bu bilgisayara açılır. Parola 8 karakterden kısaysa sunucu uyarır; her sunucuya rastgele uzun parola verilir.
- `server.secure 0` verilse de `status` "secure" dedi; anlamı araştırılmadı.

## WebRCON

`ws://127.0.0.1:<port>/<parola>`, `{"Identifier":n,"Message":"komut","Name":"SliceGame"}`.

- Yanıt aynı `Identifier` ile gelir. **Bir komuta birden çok ileti gelebilir** (`server.save` dört tane yollar), **bilinmeyen komuta hiç yanıt gelmez.**
- `Identifier` 0: günlük satırı. -1: sohbet (`Type: "Chat"`, `Message` içinde ayrıca JSON).
- Açılış bitmeden bağlantı kurulur ama komutlara yanıt gelmez.

| Ne | Komut | Biçim |
|---|---|---|
| Durum | `serverinfo` | JSON: oyuncu, kare hızı, bellek, varlık sayısı, oyun saati |
| Oyuncular | `playerlist` | JSON dizi (boş listeyle görüldü) |
| Varlık kimliği | `status` | tabloda `entityId` |
| Bir şeyin yeri | `entity.find_entity <ad>` | sabit genişlikli tablo: `entity`, `name`, `position (x, y, z)`, `rotation` |
| Önemli yerler | `world.monuments` | tür, ad, prefab, yer |
| Harita resmi | `world.rendermap` | `map_<boy>_<tohum>.png`, sunucu klasörüne. Metre başına 1 nokta, kenarda 500 metre deniz |
| Kayıt / yedek | `server.save`, `server.backup` | |

`entity.find_entity` hem oyuncuyu (`assets/prefabs/player/player`), hem dolabı (`cupboard.tool.deployed`), hem araçları buluyor. **Konumlar için eklenti gerekmez.** Denemede oyuncu varlığını konsoldan ürettik; gerçek oyuncu henüz denenmedi. Boş listede `find_entity` yalnız başlık satırı döner.

## Harita

- Konumun ortası (0, 0); x doğu, z kuzey. Dünya `-boy/2..boy/2`. **Minecraft'ta z güneye artar**: karoda ve arayüzde z ters çevrilir.
- Sunucu dünyayı `server/<identity>/proceduralmap.<boy>.<tohum>.<protokol>.map` diye kaydeder (1500 metre: 3 MB). Biçimi: 4 bayt sürüm, 8 bayt zaman, eski LZ4 akışı, protobuf. İçinde yükseklik, zemin türü, su, topoloji, yollar, nehirler ve prefab'lar var: <https://wiki.facepunch.com/rust/Map_Data>.
- Oyunun `.map`, `.png` ve paket dosyaları repoya konmaz.

## İş bölümü

1. **Servis** (`claude/rust-service`): kurulum, açma, kapama, RCON, oyuncular, `Things`, `Places`, konsol, ayarlar.
2. **Harita** (`claude/rust-map`, yeni crate `slice-rustmap`): `.map` okuyucu, 2B karo, sonra 3B arazi.
3. **Arayüz**: ana sohbet.

Sonraki adımlar: temizlik (wipe) ve takvimi, yedek, yasaklar ve ihbarlar, uMod/Carbon eklentileri, ayarlar.
