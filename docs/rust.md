# Rust oyunu

30 Aralık 2026'da gerçek sunucuyla (Steam 258550, sürüm 2638, Linux, 1500 metre, tohum 12345) denendi.
Yanıtların aslı: `crates/slice-service/tests/veri-rust/*.jsonl`. Burada yazmayan bir şey varsayılmaz, denenir.

## Kurulum

- SteamCMD, `+force_install_dir <klasör> +login anonymous +app_update 258550 validate +quit`. İndirme 1,4 GB, disk 5,3 GB. Hesap gerekmez. SteamCMD Valve'ın adresinden iner, pakete konmaz. Linux'ta 32 bit kütüphane ister (`lib32gcc-s1`).
- Facepunch sunucuyu Windows ve Linux için yayımlıyor, Mac deposu boş. Mac'te Windows sunucusu Wine ile açılır, bkz. [Mac](#mac).
- Dosyalar bütün Rust sunucularında aynıdır; bir kez iner. Sunucunun kendi verisi `server/<identity>/` altındadır.
- Facepunch 12 GB boş bellek önerir, 6000 metrede daha çok. Oyuncusuz, 2638 sürümünde en çok: 1000 metre 2,5 GB, 1500 metre 2,6 GB, 3000 metre 3,9 GB, 4500 metre 6,3 GB (üretirken). Açılırken boş bellek harita boyuna göre bundan azsa konsola uyarı düşer, açılış engellenmez. İlk açılış 1000 metrede 1, 3000 metrede 4 dakika; dünya kayıtlıyken 1000 metrede 22 sn.

### Ortak dosyalar

Oyun `<veri klasörü>/rust/` altında tek kopyadır, SteamCMD `<veri klasörü>/steam/` altındadır. Verisi her zaman `servers/<id>/server/dunya/` altındadır. Linux'ta sunucu `servers/<id>/` klasöründe çalışır; Windows sürümü ortak klasörde (aşağıda).

Denenen yollar:

| Yol | Sonuç |
|---|---|
| Çalışma dizini sunucunun klasörü, bağ yok | Açılmıyor: `Bundles/Bundles` çalışma dizininde aranıyor |
| **Aynısı, klasörde `Bundles` ve `cfg/ai` bağları** | **Çalışıyor, seçilen bu.** Kayıt, harita, `server.backup` hep sunucunun klasöründe |
| Ortak klasörde çalış, `+server.identity ../../servers/<id>` | Açılıyor ama `server.backup` yedeği ortak klasörde yanlış yere yazıyor |

**Windows sürümü ayrıdır.** Carbon'un kancası `winhttp.dll` oyunun `.exe`'sinin yanında durmak zorunda ve yüklenince çalışma dizinini o klasöre çeviriyor (`SetCurrentDirectoryW`), Carbon kapalıyken bile. Bir kez Carbon kurulunca bütün sunucular dünyasını `rust/server/dunya/` altına, yani **aynı yere** yazıyordu; yedek ve sıfırlama da boş klasöre bakıyordu. 30 Aralık 2026'da Wine'da görüldü. Bu yüzden Windows sunucusu hep ortak klasörde açılır, dünyanın yeri `+server.identity ../../servers/<id>/server/dunya` ile söylenir. İki sunucu birlikte denendi: her biri kendi klasörüne yazdı. Kullanıcının konsola yazdığı `server.backup` bu düzende ortak klasöre yazar; bizim yedeğimiz onu kullanmaz.

- `cfg/ai` botların davranışlarıdır. Bağ yokken sunucu açılıyor ama bir dakika kadar sonra konsola yüzlerce `... failed to load AI design!` düşüyor.
- Bağ Linux'ta sembolik bağ, Windows'ta klasör kavşağıdır (`mklink /J`, yönetici izni istemez). Her açılışta denetlenir; veri klasörü taşındıysa yenilenir. Sunucu silinince yalnızca bağ kalkar.
- Windows sürümü Wine 9'da bu düzenle `Server startup complete` satırına kadar açıldı. Kavşağı Wine kuramadığı için o denemede sembolik bağ kullanıldı. Gerçek Windows'ta (31 Aralık 2026, Server 2025) kavşakla açıldı. exFAT diskte kavşak kurulamaz, hata söylenir.

### SteamCMD'nin söyledikleri

- İlk çalıştırmada kendini günceller (~90 MB). Boruya bağlıyken o satırlar toptan gelir, ilerleme görünmez; oyunun kendi ilerlemesi iki saniyede bir gelir.
- `Update state (0x61) downloading, progress: 44.61 (a / b)` indirme, `0x81` doğrulama. Sonunda `Success! App '258550' fully installed.`
- Dolu diskte `Error! App '258550' state is 0x202 after update job.` ve çıkış kodu 8 (300 MB'lık diskte denendi). `0x602` indirme yarıda kesilince geldiği bildirilen koddur, biz üretemedik.
- Ağ yokken vazgeçmez, sonsuza dek `Retrying...` yazar; üç dakika ilerlemezse biz kapatırız.
- Kurulumun bittiği `steamapps/appmanifest_258550.acf` içindeki `StateFlags` 4 ile anlaşılır. Yarıda kesilen indirme kaldığı yerden sürer.
- Valve SteamCMD paketleri için özet yayımlamıyor; yalnızca HTTPS'e güvenilir.
- Windows'taki SteamCMD, **kendi yolunda** İngilizce olmayan harf varsa açılmaz (`Fatal Error: … cannot run from a folder path that includes non-English characters`, çıkış 254; Wine'da kod sayfası 1252 ve 1254 ile aynı). `+force_install_dir`'de de sistemin kod sayfasında olmayan harfi değiştirir: gerçek Windows'ta (1252) `Şans Köyü` yerine `sans köyü` klasörüne kurup "Success!" dedi. Servis bu yüzden veri klasörüne düz harfli bir yoldan ulaşır (docs/mimari.md, "Windows'ta düz yol"). Mac ve Linux sürümünde bu sınır yoktur.

## Açılış

- `-batchmode -nographics -logfile -` ile harita resmi de çıkar.
- `+server.autouploadmap false +server.autouploadmapimages false`: açık bırakılırsa sunucu haritayı Facepunch'a yüklemeye çalışır, yükleyemezse açılış dakikalarca durur (9 deneme görüldü). Veri dışarı gitmesin diye de kapalı tutulur.
- Hazır olduğunu `Server startup complete` satırı söyler. Aşamalar günlükte `[3.3s] Terrain Erosion` biçimindedir.
- `+rcon.ip 127.0.0.1` işe yarar: RCON yalnızca bu bilgisayara açılır. Her sunucuya 48 karakterlik rastgele parola verilir (`slice-rcon.json`, yalnız sahibi okur). Parola komut satırında durur, aynı bilgisayardaki başka kullanıcılar süreç listesinde görebilir.
- Steam bağlantısı `Server.steam` ile gider; bağlı olmayan sunucuya oyuncu giremez. Gerçek Linux sunucusunun bağlantısı kesilip geri verilerek görülen satırlar: `SteamServer Connected`; kesilince 0,2 sn içinde `SteamServer Disconnected (NoConnection)`, her başarısız denemede `SteamServer Connection Failure (NoConnection)`, geri gelince yine `Connected`. `Failure` tek başına kopma sayılmaz; açılıştan sonra 60 sn içinde `Connected` gelmezse `false` olur. `+server.ip 127.0.0.1` bağlantıyı bozmuyor. Steam'in kendi günlüğü: `<veri klasörü>/rust/logs/connection_log_<port>.txt`.
- `server.secure 0` verilse de `status` "secure" dedi; anlamı araştırılmadı.
- `-logfile -` ile satırlar Linux'ta da Windows'ta da (Wine) boruya gelir. RCON'a da aynı satırlar düzeyiyle (`Generic`, `Warning`, `Error`) gelir; bağlantı varken konsol oradan beslenir. RCON, dünya kurulmaya başlamadan (~11. saniye) bağlanır.
- `[2.5s] Terrain Erosion` satırı **biten** aşamayı ve süresini söyler.

- Aşamalar `State::Starting { step }` ile Türkçe ve yüzdesiz gider (`rustrun.rs`, `step_after`).

## Sunucu seçenekleri

31 Aralık 2026'da gerçek Linux sunucusuyla (2638) denendi.

### Hazır harita (`rustmapsource.rs`)

- Yalnızca `+server.levelurl` verilir, tohum ve boy verilmez. `https://` ve `file:///` kabul ediliyor.
- Oyun haritayı **kendi klasöründeki** `server/<kimlik>/` altına indirir, **çalışma dizinindeki** `server/<kimlik>/` altında arar. Linux'ta ikisi bizde ayrı yerdir; olduğu gibi bırakılınca `Could not find file …map` yazıp asılı kalıyor. Bu yüzden kimlik `ozel-<sunucu>` olur, iki yerdeki bu ad da `server/dunya/` klasörüne giden bağdır. Windows düzeninde iki klasör aynıdır, bağ gerekmez. Bilgisayardaki dosyayla gerçek Windows'ta ve gerçek Mac'te (Wine) denendi. İnternet adresinden indirme yalnız Linux'ta denendi.
- Dosyanın adı adresten gelir: `<ad>_<sayı>.map`. Dosya duruyorsa yeniden indirilmez.
- `Couldn't Download Level: ad (HTTP/1.1 404 Not Found)`: indirilemedi, kapanıyor. `World File Outdated: ad`: haritanın biçimi oyunun sürümüne uymuyor; oyun boş dünyayla açılmaya çalışıp takılıyor, biz kapatırız. Güncellemeden sonra eski haritada da beklenir.
- Kurulmadan önce harita indirilip okunur: harita değilse, sayfa açıyorsa ya da adres yalnız ev ağındaysa dünyaya dokunulmaz.
- **Bilgisayardaki dosya:** kopyası `servers/<id>/harita/` altında durur, oyuna `file:///` verilir. Facepunch'ın belgesi ([Hosting a custom map](https://wiki.facepunch.com/rust/Hosting_a_custom_map)) başkasının giremeyeceğini söylüyor. Oyunda ise `server.leveltransfer` (varsayılan açık, "the server sends the map file to clients") var; yerel haritaya yetip yetmediği **oyun istemcisi olmadan denenemedi.** Bu yüzden arayüz "arkadaşların indiremeyebilir" der, girişi kapatmaz.
- Harita değiştirmek sıfırlamadır (`SetMap`): önce yedek. Kaynağı kayıtta durur, yedekten dönünce o da döner. Takvimli sıfırlama hazır haritayı değiştirmez.

### Ek parametreler (`extra.rs`)

- Aynı ayar iki kez verilirse oyun **ilkini** dinliyor; kullanıcınınkiler sona eklendiği için bizimkileri ezemez. Yine de yönettiklerimiz ve Ayarlar'da yeri olanlar nedeniyle birlikte geri çevrilir.
- Oyun tanımadığı ayara ses çıkarmaz. Açılınca her biri konsoldan sorulur, yanıtlanmayan uyarı olarak yazılır.
- Minecraft'ta karşılığı Java seçenekleridir. Kaydetmeden önce sunucunun Java'sı onlarla açılıp denenir (`java … -version`). Bellek, jar, aracı ve komut çalıştıran seçenekler kabul edilmez.

### Kayıt, logo, kapak

`server.saveinterval` saniyedir, varsayılanı 600. `server.logoimage` ve `server.headerimage` adres ister. Önizlemeyi servis indirip küçültür, arayüz internete çıkmaz. Logo için önerilen boy 256×256, oyunda yuvarlak görünür.

### Rust+ (`rustplus.rs`)

- "connectivity test failed" uyarısının nedeni bizdik: `app.listenip 127.0.0.1` veriyorduk, Facepunch'ın sunucusu dışarıdan ulaşamıyordu. Oyuna etkisi yoktu.
- Artık istenmedikçe `+app.port 1-` verilir: port açılmaz, denetim ve uyarı olmaz. İstenirse `0.0.0.0` ve seçilen port (varsayılan oyun portu + 67, en az 10000).
- Facepunch porta **internetten** ulaşabilmelidir; ulaşamazsa oyun Rust+'ı o açılışta kapatır. Modemdeki kapısı "İnternetten girilsin" ile, oyununkinden ayrı açılır; biri açılamazsa öteki kalır. Kapı sonradan açılırsa `app.retry_initialize` ile bir kez daha denenir.
- Uyarının ardından gelen satırda evin internet adresi yazar; konsola konmaz.
- **Başarılı bağlantı denenemedi:** bu ortam Facepunch'ın kayıt adresine ulaşamıyor. Çalıştığı `app.info` yanıtının "Companion server is not enabled" olmamasından anlaşılır; başarılı yanıtın kendisi görülmedi.

## Harita dosyası ve servis

`src/rustmaps.rs`. `servers/<id>/server/dunya/` altında en son yazılan `.map` açılır, karolar `servers/<id>/slice-harita/` altında saklanır.

- Karo, yakın (`solid`) ve uzak (`far`) 3B parça adresleri Minecraft'ınkiyle aynıdır. Yalnız Rust'ta: `nobuild/{zoom}/{x}/{z}.png` (inşaat yasağı, saydam; yasak yoksa 404) ve `ground/{x}/{z}.png` (ağaçsız zemin). Adreslerde dünya hep `overworld`. `nether` ve `end` boştur.
- Dosya yokken `Map` boş alan döner; dosya oluşunca ya da değişince (temizlik) bütün karolar `Event::Tiles` ile duyurulur, arayüz `Map`'i yeniden sormalıdır. Yarım yazılmış dosya beklenir.
- Önemli yerler (`world.monuments`) her açılışta bir kez sorulur, `slice-yerler.json` dosyasında harita dosyasının adıyla saklanır; sunucu kapalıyken de bilinir, harita değişince geçersizdir.
- Beş dakika bakılmayan harita bellekten çıkar, istenince yeniden açılır.

Portlar:

| Port | Açık olduğu yer | Not |
|---|---|---|
| Oyun, UDP | dışarı | `server.port` |
| Sorgu, UDP | dışarı | `server.queryport`, oyun portundan sonraki ilk boş port. Oyun portuyla aynı ya da 0 verilirse sunucu kendisi RCON portunun bir fazlasını seçiyor |
| RCON, TCP | bu bilgisayar | her açılışta boş bir port |
| Rust+, TCP | hiç açılmaz; istenirse herkes | `+app.port 1-` tamamen kapatır. `-1` ise 1 numaralı portu herkese açıyor. Bkz. "Rust+" |

- Sunucu adındaki `"` işareti başka ayarları değiştirebiliyor: oyun komut satırını kendisi bölüyor. Adda `'` yapılır.
- Oyun portu doluysa `Couldn't create server on port ...`, dosyalar eksikse `Couldn't load root AssetBundle` yazıp **asılı kalır**; satır görülünce biz kapatırız.

## Kapanış

- `quit` dünyayı kendisi kaydeder ve çıkar (1000 metrede bir saniyeden kısa). Biz önce `server.save`, sonra `quit` deriz.
- **SIGTERM dünyayı kaydetmeden kapatır.** Servis çökünce arkada kalan sunucu bu yüzden önce RCON'dan `quit` ile kapatılır.
- Servis çöküp borunun öbür ucu kapansa da sunucu çalışmayı sürdürür.
- Açılırken komut dinlemez; o sırada durdurulursa doğrudan kapatılır.

## Yedek

`src/rustsave.rs`; liste, plan ve geri dönüş Minecraft'ınkiyle aynı altyapıdır.

- Oyunda "kaydı durdur" komutu yok. Açık sunucuda `server.save` bitince klasör yana kopyalanır, zip oradan yapılır; bunun için iki kat boş yer istenir.
- Oyun `.sav` dosyasını yerinde yeniden yazar, SQLite dosyalarını özel kilitle tutar (dışarıdan açılamaz, `database is locked`). Bu yüzden her dosya kopyalanırken değişip değişmediğine bakılır, değiştiyse yinelenir; veritabanı kopyaları `quick_check` ile sınanır. Son yazılanlar `-wal` dosyasında olabilir, birlikte kopyalanır.
- `Bundles` bağı, harita önbelleği ve RCON parolası yedeğe girmez. Geri dönüşte oyunun sürümü değişmez, dosyalar ortaktır.
- Denendi: gerçek sunucuda dolap kur, açıkken yedekle, bir dolap daha kur, kapat, geri dön: ilk dolap duruyor, ikincisi yok.

## Güncelleme

- Steam'deki en yeni yapı `+app_info_update 1 +app_info_print 258550` ile öğrenilir (`branches` → `public` → `buildid`), 4 saniye sürer. Valve'ın `UpToDateCheck` adresi işe yaramıyor: eski sürüme de "güncel" diyor.
- `Update` bütün Rust sunucuları kapalıyken çalışır, önce her birinin yedeğini alır, biri alınamazsa güncellemez.
- Saatte bir bakılır (ilki servis açıldıktan 15 saniye sonra). Yeni sürüm varsa `Server.outdated` yanar ve bütün Rust sunucularının konsoluna bir kez uyarı yazılır. Kendiliğinden güncellenmez.
- **Güncelleme dünyayı sıfırlayabilir.** 2636'dan 2638'e geçerken kayıt biçiminin numarası 290'dan 291'e çıktı; oyun `...290.sav`'ı açmadı, yeni dünya kurdu. Dosya ve yedek duruyor ama yeni sürüm onları açamaz. Olunca konsola uyarı yazılır; öncesinden bilinemiyor.

## Sıfırlama (wipe)

`src/wipe.rs`, `Ask::Wipe`. Önce yedek; alınamazsa dokunulmaz.

| Dosya (`server/dunya/`) | Ne tutar | Sıfırlamada |
|---|---|---|
| `proceduralmap.*`, `*.sav*` | harita, yapılar, eşyalar, takımlar | silinir |
| `player.states`, `player.deaths`, `relationship`, `sv.files` | oyuncu durumu, ölümler (bizim ölüm listemiz de), takım sayacı, tabela resimleri | silinir |
| `player.blueprints` | öğrenilen planlar | yalnızca istenirse |
| `clans` | klanlar | yalnızca istenirse |
| `player.identities`, `player.tokens`, `sv.ugc_moderation`, `cfg/` | adlar, Rust+ eşleşmeleri, yasaklar | durur |

- Oyun, haritası silinince ötekileri kendisi temizlemiyor: satır koyup yalnız haritayı sildik, hepsi duruyordu.
- Ne silineceği önce `slice-sifirlama.json` dosyasına yazılır; yarıda kesilirse servis ya da sunucu açılırken tamamlanır.
- 1000 metrede, sunucu açıkken istenip yeniden açılması 100 saniye sürdü.
- Rust `quit` sonrasında kendini SIGKILL ile kapatır. Kapanışın olağan olduğu `Server Shutting Down (quit)` satırından anlaşılır.

### Planlar

![Wipe planları](gorseller/wipe-planlari.jpg)

`src/wipeplan.rs`; `Ask::SaveWipe`, `DeleteWipe`, `SkipWipe`, `RunWipe`, `PreviewWipe`. Bir sunucuda en çok 20 plan. Hâlleri `Server.wipes`'tadır, servis on saniyede bir bakar. Plan yazmak hiçbir şeyi silmez; `PreviewWipe` şimdi olsa gidecek dosyaları sayar.

- **Zaman:** haftalık, ayın 1., 3. ve 5. haftası, ayın ilk haftası, oyunun günü (`Forced`) ya da bir kez. Gün ve saat servisin çalıştığı bilgisayarındır; yaz saatine geçişte saat yerinde kalır (`jiff`).
- `Forced`: ayın ilk perşembesi 19.00 Londra saati (<https://wiki.facepunch.com/rust/Server-Wipe-Timer>), Türkiye'de kışın 22.00, yazın 21.00. Güncelleme çıkınca önce o kurulur. Son bir gün içinde yayımlanmış yapı kuruluysa hemen, güncelleme çıkmadıysa en çok altı saat beklenip sıfırlanır. Öteki Rust sunucuları açıksa kapatılmaz, konsola yazılıp beklenir.
- **Kaçan sıfırlama yapılmaz.** On dakikadan geç fark edilen (bilgisayar kapalıydı) atlanır ve konsola yazılır. Zamanında fark edilip yapılamayan (yedek alınamadı, başka iş sürüyor) on dakikada bir denenir, bir saatte olmazsa atlanır.
- **Harita:** aynı, her seferinde rastgele, ya da sırayla veya karışık bir liste (tohum + boy, `.map` adresi, bu bilgisayardaki `.map`). Karışıkta hepsi bir kez gelmeden hiçbiri yinelenmez. Hazır harita sıfırlamadan hemen önce `map_intent` ile indirilip denetlenir; olmazsa dünyaya dokunulmaz. "Aynı" hazır haritayı da korur.
- **Ek dosyalar** (`src/wipefiles.rs`): sunucunun klasörüne göre desen. `..`, mutlak yol, sürücü adı ve `**` yazılamaz, bağlar izlenmez, en çok 5000 dosya. Yedeğe girmeyen dosya, `slice*` kayıtları ve `cfg/` silinmez.
- Aynı ana düşen planlar tek seferde yapılır; harita dünyayı silen ilk planındır.
- 0.4'ün tek takvimi servis açılırken "Wipe takvimi" adlı plana çevrilir; tarihi, sayacı ve tohum sırası korunur.
- Yedeğe dönmek planları değiştirmez: yedekteki eski tarih, dönülen dünyayı hemen sıfırlatırdı.
- Oyunun kendi sayacına da söylenir (`wipetimer.wipeunixtimestampoverride`, `server.tags`). Değeri alıyor ama `printwipe` "WipeTimer not found!" dedi; oyunda göründüğü doğrulanmadı.

## Ayarlar

`src/rustset.rs`, `Ask::RustSettings` ve `Ask::SetRust`. 2638 sürümünde sınandı:

- Konsoldan verilen ayar hemen işler ama yeniden başlatınca unutulur, `server.writecfg` de saklamaz. Bizde `slice.json`'da saklanır, her açılışta yeniden verilir.
- Komut satırı `server.cfg`'den üstündür (wiki tersini yazıyor).
- **`env.daylength` komut satırında sessizce yok sayılıyor.** Bu yüzden açılış bitince bütün ayarlar konsoldan da yazılır.
- Açıklamada satır sonu `\n` diye yazılır, `"` işareti `'` olur.
- Toplama oranı ayarı yok (yalnız Softcore kipinde), eklenti ister. Gece ve gündüzün uzunluğu ayrı ayarlanamıyor. `server.globalchat` artık yok.

| Alan | Oyundaki adı | Varsayılan |
|---|---|---|
| `description`, `header_image`, `website` | `server.description`, `server.headerimage`, `server.url` | boş |
| `pve` | `server.pve` | kapalı |
| `day_minutes`, `time_passes` | `env.daylength`, `env.progresstime` | 80, açık |
| `decay`, `upkeep` | `decay.scale`, `decay.upkeep` | 1, açık |
| `radiation`, `events` | `server.radiation`, `server.events` | açık |
| `idle_kick_minutes` | `server.idlekick` | 30 |
| `max_team` | `relationshipmanager.maxteamsize` | 8 |

### Yalnız bu bilgisayardan giriş

`RustSettings.only_here` ve kurarken `NewServer.only_here`; bütün sistemlerde. Açık sunucuda değişirse yeniden başlatınca geçerli olur, `restart` alanı bunu söyler. İki hâllidir: ayrı bir "yalnız ev ağı" yok, çünkü onu sağlayan sunucu değil yönlendiricidir.

- `+server.ip 127.0.0.1` ile oyun portu yalnız bu bilgisayara açılır; başka hiçbir yerden girilemez. Oyundan `connect localhost:<port>` ile girilir. Bağlantı yeri `ss` ile görüldü; Steam bağlantısı, konsol ve WebRCON gerçek Linux sunucusunda bu ayarla çalışıyor. Oyunla giriş **denenmedi.**
- **Sorgu portu bu ayarı dinlemiyor:** `server.queryport` yine bütün adreslere (`0.0.0.0`) açılıyor. Kapatılamıyor da: `0` yazınca oyun kendisi bir port seçiyor. Facepunch'a göre sunucu listede bu port üzerinden görünür (<https://wiki.facepunch.com/rust/Creating_a_hidden_whitelisted_server>); listeden saklamanın yazdığı tek yol portu güvenlik duvarında kapatmak. Bu yüzden "listede görünmez" sözü verilmez; görünse de girilemez.
- Ev ağında yönlendiricide port açılmadıkça dışarıdan girilmesi ve sorulması beklenmez (denenmedi). Facepunch yerel ağ için `+server.ip <yerel adres>` da öneriyor; o zaman `localhost` ile giriş ve adres değişince açılış beklenmez (denenmedi).

## Yetkililer

`src/ruststaff.rs`, `Ask::Staff` ve `Ask::SetStaff`. Kayıt `server/dunya/cfg/users.cfg`: `ownerid 7656... "ad" "neden"`, `moderatorid ...`.

- `Owner` (yetki 2) her şeyi yapar, yetki de verir; `Moderator` (yetki 1) veremez. Bir oyuncunun tek rolü olur, yenisi eskisinin yerine geçer.
- Oyunda listeyi söyleyen komut yok. Açıkken `server.writecfg` yazdırılıp dosya okunur, kapalıyken dosya değiştirilir; oyun açılınca onu tanıyor.
- SteamID64 17 hanelidir ve `7656119` ile başlar. Oyuncu kendisininkini Steam'de **Hesap ayrıntıları** sayfasının başında görür.
- Kendini sahip yapan oyuncu: oyundaysa çıkıp yeniden girsin, F1 ile konsolu açıp yetki isteyen bir komut yazsın (`status` gibi). Yetkisi varsa sunucunun yanıtı gelir. **Bu adım oyunda denenmedi,** burada istemci yok.
- Yedeğe dönünce yetkililer de yedekteki hâline döner.

## İhbarlar (F7)

`src/rustreport.rs`, `Event::Report`, `Ask::Reports`. Son 100 ihbar `slice-ihbarlar.json` dosyasındadır.

- **Biçim gerçek ihbarla doğrulanmadı.** [Belge](https://wiki.facepunch.com/rust/receiving-reports) yalnızca `server.printreportstoconsole` açıkken konsola özet yazıldığını söylüyor. İki yol da dinlenir: içinde `reported` ve SteamID geçen satır, RCON'un `Type: "Report"` iletisi. İkisi birden gelirse birleştirilir, okunamayan alan boş kalır, satırın aslı saklanır.
- Belgeye göre oyuncu ihbarları konsola, hata ve öneri bildirimleri `server.reportsserverendpoint` adresine gidiyor. İkincisi dinlenmiyor.

## Ölümler

`src/rustdeath.rs`, `Event::Death`, `Ask::Deaths`. Sunucu ölümleri konsola kendiliğinden yazar, ayar gerekmez. Son 500 ölüm `slice-olumler.json` dosyasındadır; yerler eski haritaya ait olacağı için sıfırlamada silinir. Kurbanın numarası SteamID64 değilse (bot, NPC) alınmaz.

| Satır | Neden | Görüldü mü |
|---|---|---|
| `65[65] was killed by Scientist[64] at (42.00, 40.00, 40.00)` | `Npc` | **evet**, konsoldan üretilen oyuncu varlığıyla |
| `61[61] was killed by Suicide at (5.00, 60.00, -9.00)` | `Suicide` | **evet**, `killplayer` komutuyla |
| `Ali[7656...] was killed by Can[7656...] at (...)` | `Player` | hayır; `ad[SteamID] was killed by ad[SteamID]` yayımlanmış örneklerde var |
| `... was killed by fall at (...)` | `Fall` | hayır; parça oyunun içinde var |
| `... died (Hunger)` | `Other` | hayır; yalnız ` died (` parçası var |

- Gerçek oyuncunun ölümü hiç görülmedi. Tanınmayan neden `Other` olur, satırın aslı `raw` alanındadır.
- Silah ve uzaklık yazmaz. `player.deaths` veritabanı ayrıntı tutuyor ama açıkken kilitli ve biçimi belgesiz.

## Steam yüzü: açık kalan soru

Profil resmi kullanıcı istediği için eklendi (aşağıda). Önce şu nedenlerle yapılmamıştı, hâlâ geçerlidir:

- Steam Abonelik Sözleşmesi 4.C, Steam'le insan denetiminde olmayan sistemlerle etkileşimi yasaklıyor; herkese açık topluluk sayfalarının buna girip girmediği açık değil. İstek hesapsız gider, oturum ya da çerez kullanılmaz; oyuncu başına günde en çok bir sayfa.
- Valve bu XML'i "kullanımdan kalktı" diye işaretliyor, bir gün kapanabilir; o zaman resim görünmez, başka bir şey bozulmaz. Önerdiği Web API kişisel anahtar ister, uygulamaya gömülemez.

Adlar oyunun kendisinden gelir (`playerlist`).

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

`entity.find_entity` hem oyuncuyu (`assets/prefabs/player/player`), hem dolabı (`cupboard.tool.deployed`), hem araçları buluyor. **Konumlar için eklenti gerekmez.** Denemede oyuncu varlığını konsoldan ürettik; gerçek oyuncu henüz denenmedi. Boş listede `find_entity` yalnız başlık satırı döner. Süzgeçsiz yazılırsa bütün varlıkları döker (binlerce satır).

### Servisin sordukları

`src/rusttrack.rs`. Arayüz bağlı değilken yalnızca 15 saniyede bir `playerlist` sorulur.

| Komut | Sıklık | Bedeli (3000 metre, 43.673 varlık) |
|---|---|---|
| `playerlist`, `server.playerlistpos` | 2 sn (ikincisi biri oyundayken) | 0,3 ms |
| `serverinfo` (kare hızı, sürüm) | 5 sn | 0,4 ms |
| `entity.find_entity ...` | yalnızca `playerlistpos` okunamazsa, 5 sn | **13 ms**, varlık sayısıyla artar; `find_id` de 8 ms |

- `server.playerlistpos` bağlı oyuncuları yerleriyle verir, varlıkları taramaz (`SteamID DisplayName POS ROT`). **Dolu hâli gerçek oyuncuyla görülmedi**; üç kez okunamazsa `status` + `find_entity` yoluna geçilir.
- `Player.yaw`: `ROT` açı değil, gövdenin baktığı yönün birim vektörüdür (`PlayerEyes.BodyForward`); açıya çevrilir. Canlı bağlantı varken oyunun kendi açısından (`viewAngles`) gelir. Oyunda 0 kuzey, Minecraft'ta 0 güney; 180 eklenir. Gerçek oyuncunun bakışıyla karşılaştırılmadı.
- İşlem geçmişi (`rustdeed.rs`): yalnız panelin atma, yasaklama, yasak kaldırma ve yetki işlemleri. Oyun içinden ya da konsola elle yazılarak yapılanlar kaydedilmez, o satırlar gerçek oyuncuyla görülmedi.
- `playerlist` alanları yayımlanmış örneklerden: `SteamID`, `DisplayName`, `Ping`, `ConnectedSeconds`, `Health`, `Address`... Oyuncunun IP adresi alınmaz.
- WebSocket `ping`'ine yanıt vermez; ping atan istemci 40 saniyede bir kopar. Biz atmayız.
- Sohbet: `Channel` 0 herkes, 1 takım, 2 sunucu (`say`; `UserId` 0).
- `banid <kimlik> "ad" "neden"` → `Banned User: ...` ya da `... is already banned`. `unban` → `Unbanned User` ya da `... isn't banned`. `kick` bulamazsa `Player not found`; bulunca ne dediği görülmedi.
- Yasaklar `server/dunya/cfg/bans.cfg` dosyasına yalnızca `server.writecfg` ya da `quit` ile yazılır; biz her değişiklikten sonra yazdırırız.

### Araçlar, helikopterler, dolaplar, hayvanlar

**Hayvanlar** (31 Aralık 2026'da eklendi; öncesinde hiç sorulmuyordu): `entity.find_entity rust.ai/agents` karadaki bütün hayvanları tek seferde verir, sonradan eklenen timsah ve kedigiller dahil; köpekbalığı ayrı yoldadır (`simpleshark`). 3500'lük gerçek haritada: `bear` 24, `polarbear` 12, `wolf2` 22, `boar` 61, `stag` 34, `chicken` 34, `snake.entity` 61, `sheep` 21, `cow` 17, `bull` 5, `crocodile` 7, `panther` 2, `simpleshark` 70. Kaplan görülmedi, adı oyunun dilinden tahmindir. Yengeç, kurbağa, tavşan, kuş sürüsü gibi süs canlıları, bilim insanları, tünel sakinleri ve leşler elenir. Sunucu açıldıktan sonra hayvanların doğması bir dakika kadar sürer. Uzaktan yalnız ayılar ve öteki yırtıcılar, yaklaşınca hepsi görünür. Sorular 2 saniyede birden sık değildir; hayvanlar her 3 – 5 soruda bir yenilenir (yaklaşık 10 saniye). Oyunun içine canlı bağlantı gelirse sıklaşabilir.

**Süzgeçler** (`filters.rs`): yapılar, araçlar, hayvanlar, dolaplar, ölümler, inşaat yasağı ayrı ayrı açılıp kapanır. Açık: dolu yeşil ve sayı. Kapalı: boş, sönük ve üstü çizik. Görüntüleri `docs/gorseller/rust-hayvanlar.jpg`, `rust-suzgecler.jpg` (yakın, yasak açık) ve `rust-suzgec-kapali.jpg` (hayvanlar kapalı).


`src/rustthings.rs`, `Ask::Things`. Adlar gerçek sunucuda üretilerek görüldü.

| Süzgeç | Gelenler |
|---|---|
| `content/vehicles` | `cargoshiptest` (kargo gemisi), `minicopter.entity`, `scraptransporthelicopter`, `attackhelicopter.entity`, `2module_car_spawned.entity` (3, 4), `rowboat`, `rhib`, `rhib.deepsea`, `kayak`, `tugboat`, `ptboat`, `ptboat.deepsea`, `submarinesolo.entity`, `submarineduo.entity`, `ridablehorse`, `pedalbike`, `pedaltrike`, `motorbike`, `motorbike_sidecar`, `snowmobile`, `workcart.entity`, `magnetcrane.entity`, `mlrs.entity`, `batteringram.entity`, `siegetower.entity`, `catapult.entity`, `ballista.entity` |
| `"npc/patrol helicopter"` | `patrolhelicopter` |
| `cupboard.tool` | `cupboard.tool.deployed`, `...retro.deployed`, `...shockbyte.deployed` |
| `npc/ch47` | `ch47.entity`, `ch47scientists.entity` |
| `bradleyapc`, `hotairballoon`, `travellingvendor` | aynı ad |

- Aracın kendisinin `parent` sütunu 0'dır; koltuk, depo ve motor ona bağlıdır, alınmaz. Gemideki bot gibi bağlı araçlar adından tanınır. Enkaz (`shreddable_...`) ve duran vagon (`....static`) alınmaz.
- Yalnızca son 20 saniyede `Things` istendiyse sorulur. İlk istek bütün listeyi bekler (yarım saniye kadar), sonrakiler eldekini hemen alır. 44 bin varlıkta araçlar ve helikopter yaklaşık 8 saniyede, ötekiler 40 saniyede bir yenilenir; varlık arttıkça seyrekleşir.
- 3000 metrede sorular açıkken ve kapalıyken ortalama kare hızı aynı kaldı (227 – 238), en düşüğü 235'ten 222'ye indi. Oyuncusuz sunucuda ölçüldü.

## Canlı bağlantı: oyunun içindeki uç

`rustlive.rs` ve `rustagent/`. Konsol oyuncunun eşyalarını, açlığını ve suyunu söylemez, konumu 2 saniyede bir söyler. Bunun için oyunun içine küçük bir DLL yüklenir.

**Neden `HarmonyMods`:** oyunun sade sürümünde de vardır (`Rust.Harmony.dll`); klasördeki her DLL oyun açılırken yüklenir, yükleme hatası yakalanır ve sunucu açılmayı sürdürür. Kodundan ve denemeyle görülenler:

- **"Modded" görünmez.** Oyun, sunucu listesindeki etiketleri Harmony'ye bakmadan yazar. Yüklü modların adı yalnız Facepunch'ın performans istatistiğinde geçer (`harmony_mods`). Biz oynanışı değiştirmiyoruz, ama Facepunch'ın kuralı değişirse yeniden bakılmalıdır.
- **Oyunun işlevleri yamanmaz**, DLL oyunun sınıflarına derlenmiş bağ taşımaz; adlarıyla arar. Aylık güncellemede bir ad değişirse o özellik hata verir ya da bağlantı susar, sunucu açılır.
- Klasör ortaktır, DLL'i bütün sunucular yükler; `SLICE_CANLI` ortam değişkeni olmayan uyur.
- Oyunun dosyası repoya girmez: derlerken yalnız elle yazılmış bir arayüz imzası kullanılır.

| İş | Oyunda ne yapılır |
|---|---|
| Eşyalar | `inventory.containerBelt/Main/Wear` → 0-5, 10-33, 100-107 |
| Can, açlık, su | `_health`, `metabolism.calories/hydration` |
| Koyma | `ItemManager.Create`, `MoveToContainer`. Oradaki önce çıkarılır, yenisi giremezse geri konur |
| Taşıma | `MoveToContainer`, takasla. Aynı eşya da birleşmez, yer değiştirir |

- `was` tutmazsa dokunulmaz. Yığından fazlası ("en çok 1000"), giyilemeyen, başka giysiyle uyuşmayan (oyun kendisi olsa ötekini çantaya ya da **yere** atardı), kilitli envanter, içi dolu sırt çantasının üstü: hepsi açık hata, hiçbir şey değişmez.
- Uyuyan ve ölü oyuncuya dokunulmaz.
- Can en az 1: oyunun `SetHealth`'i 0'da öldürmez, yarım bırakır.
- Denenen: gerçek Linux sunucusu 2638 ve Wine 9'da Windows sunucusu, sahte oyuncu gövdesiyle (`tests/gercek_canli.rs`). **Gerçek oyuncuyla ve Mac'te denenmedi:** değişikliğin oyuncunun ekranında hemen görünmesi beklenir, görülmedi.

`inventory.giveto` SteamID'yle de adla da çalışıyor; verdiği eşyanın çantaya girdiği uçtan görüldü. Servis artık arayüzden ad gelse de komuta SteamID yazar.

**Steam resmi** (`steamface.rs`): `/v1/faces/<SteamID64>.png`. Önceden 404 dönüyordu, çünkü 17 haneli kimlik Minecraft adı sanılıp reddediliyordu. `steamcommunity.com/profiles/<id>?xml=1` sayfasındaki `avatarFull` indirilir (184×184), bir gün saklanır; yalnız `*.steamstatic.com`'dan. Steam'e oyuncunun SteamID'si gider.

## Harita

- Konumun ortası (0, 0); x doğu, z kuzey. Dünya `-boy/2..boy/2`. **Minecraft'ta z güneye artar**: karoda ve arayüzde z ters çevrilir.
- Sunucu dünyayı `server/<identity>/proceduralmap.<boy>.<tohum>.<protokol>.map` diye kaydeder (1500 metre: 3 MB). Biçimi: 4 bayt sürüm, 8 bayt zaman, eski LZ4 akışı, protobuf. İçinde yükseklik, zemin türü, su, topoloji, yollar, nehirler ve prefab'lar var: <https://wiki.facepunch.com/rust/Map_Data>.
- Oyunun `.map`, `.png` ve paket dosyaları repoya konmaz.

## Eklentiler

Kod: `carbon.rs` (iki çatının klasörü: Carbon'u kurmak, eklenti dosyası, ayar, hata satırları, geçiş), `oxide.rs` (Oxide'ın oyuna yerleşmesi), `carbonwork.rs` (istekler ve indirme). Sunucu **sade**, **Carbon**'lu ya da **Oxide**'lıdır; ikisi birden kurulmaz. Carbon'un yapımı **Release** (modüller yalnız onda).

### Carbon

- **Kurmak:** kullanıcı isteyince, sunucu kapalıyken. Sürüm `api.carbonmod.gg`'den, paketin boyu ve SHA-256 özeti GitHub'ın yayım bilgisinden, paket GitHub'dan. Özeti tutmayan paket açılmaz. Gösterilen sürümden başkası kurulmaz. Ekran, kurmadan önce sunucunun "Modded" listesine düşeceğini söyler.
- **Yeri:** sunucunun kendi `carbon/` klasörü. Ayarları ayrı klasöre koyan düzen denendi: Carbon o klasörü dinlemedi, istatistik ve kendini güncelleme açık kaldı. Bu yüzden tek klasör; yedek yalnızca yeniden inen parçalarını atlar (`backup::REMADE`).
- **Dışarıya istek:** her açılıştan önce `config.json`'da kendini güncelleme ve istatistik kapatılır. İlk kurulumda yönetici paneli kapatılır, `ImageDatabase`'in açılışta resim indirmesi de (bu modül kapatılamıyor, `cdn.carbonmod.gg`'ye bağlanıyordu). Bu ayarlarla açılıştan sonraki ~12 saniyeye kadar Carbon, Codefling, uMod ve GitHub'a hiç istek görülmedi (`strace`).
- **Eklenti:** kullanıcının kendi `.cs` dosyası. Önce okunur ve gösterilir (`ReadPlugin`), sonra aynı özetle eklenir (`AddPlugin`). Kapalı eklentinin adı `.cs.kapali`. Ekleme, açma, kapama ve ayar **çalışan sunucuda** geçerli olur; ayardan sonra `c.reload` gönderilir.
- **Hatalar:** Carbon'un satırlarından okunur. Açılıştakiler RCON'dan önce sürecin çıktısına, sonrakiler RCON konsoluna, `c.reload` sonrasındakiler komutun yanıtına gelir; üçüne de bakılır. Satırın başı aranır, sohbete aynı sözü yazmak hata göstermez.
- **Windows:** `winhttp.dll` ve `doorstop_config.ini` ortak oyun klasöründe durur, `enabled = false`. Yalnız Carbon'lu sunucu `--doorstop-enabled true` ile açar.
- **Ağ yokken:** `Framework` en çok 3 saniye bekler, kurulu sürümü yine söyler; yeni sürüm bilinmiyorsa boştur.
- **Örnekler:** `crates/slice-service/tests/carbon-ornek/`: çalışan `SliceDeneme.cs`, bilerek bozuk `SliceBozuk.cs`, çarpanları ölçen `SliceOlcu.cs`.

Denenen: gerçek sunucu 2638 ve gerçek paketle Linux'ta `tests/gercek_carbon.rs` (kurma, ekleme, canlı ayar, derleme hatası ve düzelmesi, kapatma, kaldırma). GitHub'ın gerçek yayım bilgisiyle indirme ve kurma, gerçek Windows'ta denendi (`tools/paket/rust_deneme.py`). Denenmeyen: gerçek Windows'ta eklenti derlemek, gerçek oyuncu.

### Oxide

- **Yeri:** Oxide oyunun `Managed` klasöründeki dll'lerin üstüne yazar, oyun ise bütün sunucularındır. Bu yüzden sunucunun klasöründe oyunun ikinci bir yüzü durur: `oxide-oyun/`. Program ve `Managed` (78 MB) gerçek kopyadır, gerisi ortak oyuna bağdır (Windows'ta klasöre kavşak, dosyaya sabit bağ). Oxide yalnız oraya yazar. Kaldırmak klasörü silmektir, "asıl dosyaları geri koymak" gerekmez. `winhttp.dll` kopyaya alınmaz; bu yüzden Windows'ta da sunucu kendi klasöründe açılır.
- **Oyuna uyuyor mu:** her .NET derlemesinin bir kimliği vardır (MVID). Oxide'ın yamaladığı `Assembly-CSharp.dll` aslının kimliğini taşır. Paketinki kurulu oyununkiyle aynı değilse kurulmaz. Linux ve Windows paketlerinde, uyan ve uymayan sürümle görüldü.
- **Oyun güncellenince:** açılıştan önce ortak dosyaların boyu ve zamanı kopya çıkarılırkenkiyle karşılaştırılır. Kimlik aynıysa kopya eldeki paketten yenilenir. Değişmişse sunucu açılmaz, "yeni Oxide bekleniyor" der. Öteki sunucular etkilenmez.
- **Canlı bağlantı:** oyun `HarmonyMods`'u programının yanında aradığı için uç (`slice-canli.dll`) Oxide'lı sunucuda kopyanın içine konur.
- **Paket:** GitHub'daki son yayımdan (`OxideMod/Oxide.Rust`), özeti GitHub'ın bilgisinden. Özeti tutmayan açılmaz. `downloads.oxidemod.com` özet vermiyor, kullanılmaz.
- **Oxide'ın kendi istekleri:** ilk açılışta derleyicisini (`Oxide.Compiler`, 128 MB) kendi adresinden indirir ve sunucunun klasörüne koyar; dış adresini öğrenmek için de bir servise sorar. Bunları biz yapmıyoruz, kapatan ayarı görülmedi. Derleyici yedeğe girmez, Oxide kaldırılınca silinir.
- **Komutlar:** Oxide yeni ve silinen dosyayı görür, yerine geçeni ve adı değişeni görmez. Ekleyince ve açınca `oxide.reload`, kapatınca `oxide.unload` gönderilir.
- **Konsol:** renkli konsolu (`OxideConsole`) her açılıştan önce kapatılır. O zaman satırların başına `[Oxide] 11:51 [Error]` gelir; hataları okurken atılır.
- `-oxide.directory` Linux'ta tam yolu kabul etmiyor (baştaki `/`'ı atıp içeride klasör açıyor). Verilmez; Oxide çalışma dizinindeki `oxide/`'ı kullanır.

Denenen (31 Aralık 2026, `tests/gercek_carbon.rs`, gerçek sunucu 2638 ve Oxide 2.0.8158): Linux'ta kurma, `oxide.version`, ekleme, canlı ayar, derleme hatası ve düzelmesi, kapatma, açma, silme, Carbon'a geçiş ve dönüş, kaldırıp sade açma; her adımdan sonra ortak oyunun dosyaları aynıydı. Aynısı Windows derlemesiyle Wine 11.0'da. **Wine 9'da Oxide'ın derleyicisi çöküyor**, eklenti derlenmiyor; Mac'te kurduğumuz sürüm 11'dir. Denenmeyen: gerçek Windows, gerçek Mac, gerçek oyuncu, oyunun gerçekten güncellenmesi (uymayan paketle denendi), GitHub'ın Oxide yayım bilgisi (bu ortamda kapalı).

### Birinden öbürüne geçiş

Eklentiler (kapalı olanlar da), ayarları, verileri ve dilleri taşınır: `carbon/plugins|configs|data|lang` ↔ `oxide/plugins|config|data|lang`. Önce yedek alınır, sonra kopyalanır, yenisi kurulur, en son eskisinin programı ve eklenti dosyaları gider. Eskisinin ayar ve verisi yerinde kalır, sonraki geçişte yenilenir.

**Taşınmaz:** oyunculara verilmiş eklenti izinleri ve gruplar (`oxide.*.data`, Carbon'unkiler), Carbon'un modülleri (2x, 5x). Yalnız Carbon için yazılmış eklenti (`Carbon.` ad alanı ya da `CarbonPlugin`) Oxide'da derlenmez; geçişten önce adıyla söylenir, Oxide'lı sunucuya eklenmez.

### Mağazalar

uMod ve Codefling'in **listesi uygulamada kurulmaz**, API'lerine istek gitmez, sayfalarından bilgi okunmaz. Sitenin **kendi sayfası** uygulamanın içinde açılır (`web.rs`): üstte bizim çubuğumuz, altında işletim sisteminin tarayıcı görünümü. Aranacak söz, fiyat ve sıra yalnız açılacak adresi belirler (`store.rs`). Satın alma ve giriş sitede olur. Minecraft'ta CurseForge aynı yoldan geçer.

- **Görünüm** (`webview.rs`): `wry`; Mac'te WKWebView, Windows'ta WebView2. Linux'ta ve WebView2'si olmayan Windows'ta site kullanıcının tarayıcısında açılır, inen dosya İndirilenler'de yakalanır (`bring.rs`).
- **Sayfaya dokunulmaz:** betik eklenmez, içerik okunmaz, sayfadan bize kapı açılmaz. Gelen haberler: adres, açıldı/açılamadı, indirme.
- **İndirme:** yalnız `.cs` ve `.zip` (Minecraft'ta `.jar`) iner, veri klasöründeki `gelen/site-N/`'ye; sonra olağan onay kartı çıkar. Başka uzantı geri çevrilir ve söylenir. SmartScreen açık bırakılır (`wry` kendiliğinden kapatıyor).
- **Adres:** yalnız http ve https açılır. Bulunulan alan adı ve şifreli olup olmadığı çubukta yazar. Yeni pencere isteyen bağlantı aynı görünümde açılır. Kamera, konum, bildirim gibi izinler hep reddedilir.
- **Oturum:** çerezler kalıcıdır. Windows'ta `<veri klasörü>/tarayici/`; Mac'te macOS yerini kendi seçer (`~/Library/WebKit`), macOS 14'ten beri uygulamaya ayrılmış alanda. "Oturumu sil" hepsini siler. Google gömülü tarayıcıdan girişi reddediyor; orada "Tarayıcıda aç" kalır.
- **Çizim:** görünüm bizim çizimimizin üstündedir. Üstüne bizim bir kartımız gelecekse (onay, giriş izni, arama listesi) gizlenir; başka sayfada 10 dakika kalırsa kapatılıp belleği bırakılır.
- **Denenen** (31 Aralık 2026, `tools/paket/tarayici.py`, GitHub'ın macOS 15 ve Windows Server 2025 makinelerinde gerçek pencere, debug derleme): açılma, arama, `.exe`'nin geri çevrilmesi, yeni pencere bağlantısı, soru çıkınca gizlenip geri gelme, pencere boyu, `.cs` indirip onay kartı, oturum silme; uMod ve Codefling'de birer arama. Ek bellek gerçek sitede Mac'te ~400–520 MB, Windows'ta ~190 MB; Mac paketi 128 KB büyüdü. **Denenmeyen:** %150 ölçek, Retina ekran, Codefling'e giriş, siteden gerçek eklenti indirmek, CurseForge sayfası.

Koşullar:

- **Codefling** ([Community Guidelines](https://codefling.com/guidelines), "API Access and Usage", 31 Aralık 2026'da okundu): resmî API'si var, ama yazılı izin olmadan API'den alınan ad, açıklama, fiyat ya da dosyayla Codefling dışında gösterim, dağıtım, katalog ya da indirme servisi yapmak yasak. İstersek yazılı izin sorulabilir. Sitenin kendi sayfasını bir tarayıcı görünümünde açmak bunlardan değildir.
- **uMod / OxideMod** ([Terms of Use](https://oxidemod.com/legal/terms-of-use), 13 Aralık 2026): siteyi taramak ve veri madenciliği yasak, indirmek için 18 yaş şartı var; ekranda yazar. Aşağıdaki eski arama ucu hâlâ yanıt veriyor, ama belgelenmemiş; bu koşullara girmediğini gösteren bir şey yok.
- Süzgeçlerin adresleri sitelerin kendi sayfalarından, elle seçilerek görüldü. Site değişirse yalnız süzgeç uygulanmaz.

Paketteki eklentiler sırayla gösterilip sorulur. Ayar, resim, harita gibi öteki dosyalar eklenmez, sayısı söylenir. Paket diske açılmaz.

### Çarpanlar

Yalnız Carbon'da. Carbon'un iki modülü, `Ask::Modules` ve `Ask::SetModules`: toplama (`GatherManager`) ve yığın (`StackManager`), 1..=100. Dosyaları `carbon/modules/<Ad>/config.json`.

- Toplama, dosyadaki dört bölümün `*` değerini birlikte yazar: `Gather`, `Pickup`, `Quarry`, `Excavator`. Okurken `Gather`'ınki gösterilir. Tohumlar ve kafatasları Carbon'un varsayılanında 1'dir, `StackManager` de suyu atlar; öyle kalır.
- 1 yazılınca modül kapanır. Kullanıcı eşya ya da tür başına başka değer yazdıysa açık kalır, o değerlere dokunulmaz. Bozuk dosya değiştirilmez.
- Açık sunucuda sıra: `c.setmodule <Ad> 0`, dosya, `c.loadmodule <Ad>`, `c.setmodule <Ad> 1`. Carbon her açıp kapatmada bellektekini dosyaya yazdığı için dosya kapatmadan sonra değişir. Yanıtın ilk satırı (`Rolling back item manager`) dosya yazılmadan gelebiliyor ve çarpan eski değerine dönüyordu; bu yüzden her komutun bittiği, arkasından sorulan `version` yanıtlanınca anlaşılır. Sunucu açılırken komut dinlemez, istek hata döner.
- Gerçek sunucuda `SliceOlcu.cs` ile ölçüldü: açılışta 3 ve 2 iken 100 odun 300, odun yığını 2000; canlı değişince 150 ve 5000; ikisi de 1 olunca 100 ve 1000. Yerden alma, taş ocağı ve kazıcı ayrıca ölçülmedi. Gerçek oyuncuyla denenmedi.

### İzin listesi: denenmedi, kapalı

Carbon'un `Whitelist` modülüyle yapılabilir (`c.usergroup add <steamid> whitelisted`), ama listede olmayanın geri çevrildiği gerçek oyuncu olmadan denenemedi. Denenene kadar açılmayacak; Rust sunucusunda izin listesi yok.

## Eklentiler: araştırma

30 Aralık 2026, sunucu 2638, Linux. Denemelerde uMod'dan eklenti kurulmadı, kendi yazdığımız küçük Oxide eklentisi kullanıldı.

### İki çatı

| | Carbon 2.0.274 | Oxide 2.0.8159 |
|---|---|---|
| Lisans | GPL-3.0 | MIT |
| Oyun dosyaları | **Değişmez.** Açılışta araya girer (Doorstop) | `Managed` içinde 11 dosyanın üstüne yazar, 23 dosya ekler |
| Yalnız bir sunucuda açmak | Ortam değişkeni ve komut satırıyla, **denendi** | Oyunun ayrı bir kopyası gerekir (`Managed` 78 MB, gerisi bağ), **denendi** |
| Özgün hâle dönüş | Klasörü silmek yeter | Dosyaları geri koymak ya da SteamCMD ile doğrulamak |
| Oyun güncellenince | Dosyası durur; uyumlu sürümü gerekir | SteamCMD üstüne yazar, yeniden kurulmalı |
| Oxide eklentisi | Çalıştırır, denendi | Çalıştırır |
| İndirme | GitHub sürümleri, `Carbon.<Linux/Windows>.<Release/Minimal>` | GitHub sürümleri ya da `downloads.oxidemod.com` |

GPL olan Carbon bizim programımıza bağlanmaz ve pakete konmaz; kullanıcı isterse kendi adresinden iner, ayrı süreçte (oyun sunucusunda) çalışır.

### Carbon'la denenenler

Sunucunun kendi klasöründe `carbon/` durur:

- Ortam: `DOORSTOP_ENABLED=1`, `DOORSTOP_TARGET_ASSEMBLY=<sunucu>/carbon/managed/Carbon.Preloader.dll`, `LD_PRELOAD=<sunucu>/carbon/libdoorstop.so`.
- Komut satırı: `-carbon.rootdir <sunucu>/carbon -carbon.rustrootdir <ortak oyun klasörü>`.
- Carbon'lu ve sade iki sunucu aynı anda, aynı oyun dosyalarıyla çalıştı. Sade olan `modded: false` dedi. Ortak klasörün 1827 dosyasının boyu ve zamanı, `Managed` içindekilerin özeti önce ve sonra aynı.
- Eklenti `carbon/plugins/*.cs`, ayarı `carbon/configs/*.json` (Oxide'da `oxide/config`). Dosyanın adı `.cs.kapali` yapılınca birkaç saniyede kapandı, geri alınınca yeni ayarla açıldı: **yeniden başlatmak gerekmiyor.** Derlenmeyen eklenti nedenini konsola yazar.
- `c.plugins` yüklenenleri tablo olarak verir.
- `carbon/config.json` içinde kapatılmalı: `SelfUpdating` (açılışta kendini günceller, özetsiz), `Analytics`. `Release` yapımı yönetici paneli için Codefling'den bilgi çeker; `Minimal` yapımı da açıldı, onda panel ve modüller yoktur.
- Windows'ta araya giren `winhttp.dll` oyunun `.exe`'sinin yanında, yani ortak klasörde durmak zorunda. Wine'da denendi: ortak dosyayla Carbon yalnızca onu isteyen sunucuya yüklendi. Gerçek Windows'ta Carbon'lu ve sade iki sunucu birlikte çalıştı, dünyaları ayrı klasörlere yazıldı. Carbon açılışta konsola adını yazmaz; yüklendiği `c.version` ile görülür.

### Sunucu listesindeki yeri

Çatı kurulunca sunucu "modded" görünür (günlükte `modded: true, mod_framework: carbon`). İki çatıda da bunu kapatan ayar var, ama Oxide'ın kendi uyarısına göre Facepunch "Community" bölümünde yalnızca oyunu etkilemeyen yönetici araçlarına izin veriyor. Biz bu ayarı kapatmamalıyız.

### uMod

- `umod.org` artık OxideMod'un (Oxide B.V.) parçası; sayfaları `oxidemod.com`'a yönleniyor.
- Arama hâlâ çalışıyor, anahtar istemiyor: `https://umod.org/plugins/search.json?query=&page=1&sort=downloads&sortdir=desc&categories=rust`, sayfada 10 sonuç. Ad, yazar, indirilme, sürüm ve `latest_release_version_checksum` verir. Özet dosyanın **SHA-1**'idir (bir dosyada karşılaştırıldı, tuttu). Lisans yalnızca `https://umod.org/plugins/<slug>.json` içinde. Bu uç belgelenmemiş, kalkabilir.
- Resmî API (`oxidemod.com/docs/api`) hesap anahtarı istiyor ve "yapım aşamasında, güvenmeyin" diyor.
- **Kullanım koşulları** (13 Aralık 2026): indirmek için **18 yaş** şartı var; siteyi "scrape" etmek ve API sınırlarını aşmak yasak; lisansı yazmayan eklenti standart lisansla gelir, kopyası başkasına verilemez. Koşullar eklentinin güvenli olduğuna söz vermiyor. Eski `umod.org` ucunun bu koşullara girip girmediği açık yazmıyor.

### Bulunan hata: botların davranışı

Oyun, botların davranışını da **çalışma dizininden** okuyor: `cfg/ai/` (34 dosya, 140 KB). Sunucu klasöründe yalnızca `Bundles` bağı olduğu için bot haritası bitince `... failed to load AI design!` yazılıyor. İki sade sunucuyla denendi: bağsız olanda 91 hata, `cfg/ai` bağlı olanda 0. Eklentilerle ilgisi yok.

## İş bölümü

1. **Servis** (`claude/rust-service`): kurulum, açma, kapama, RCON, oyuncular, `Things`, `Places`, konsol, ayarlar.
2. **Harita** (`claude/rust-map`, yeni crate `slice-rustmap`): `.map` okuyucu, 2B karo, sonra 3B arazi.
3. **Arayüz**: ana sohbet.

Sonraki adımlar: temizlik (wipe) ve takvimi, ihbarlar, izin listesi. Gerçek oyuncuyla ve gerçek Windows'ta deneme bekliyor.

## Mac

`src/wine.rs`. Mac'te Facepunch'ın **Windows** sunucusu [Wine](https://www.winehq.org) ile açılır. Kurulum, konsol, yedek, sıfırlama, harita ve eklentiler aynı koddur; Wine yalnızca açılışta ve kapanışta araya girer.

Amaç gerçek bir sunucu değil: bir iki kişinin kendi Mac'inde eklenti ve özellik denemesi. Bu yüzden Mac'te harita boyu söylenmezse 1000 metre olur (ötekilerde 3000).

### Nasıl çalışır

- Wine ayrı bir programdır, lisansı LGPL. **Bizim pakete girmez.** Yalnızca Mac'te Rust sunucusu kurulurken Gcenx'in derlemesinden iner (`wine-stable` 11.0_1); sürüm ve özet kodda sabittir, özet tutmazsa kurulmaz.
- Her şeyi `<veri klasörü>/wine/` altındadır: `program/` Wine'ın kendisi, `onek/` sanal Windows, `ev/` boş ev klasörü. `/Applications`'a yazılmaz, yönetici parolası istenmez.
- Oyunu SteamCMD'nin Mac sürümü indirir, `+@sSteamCmdForcePlatformType windows` ile.
- Apple işlemcide Rosetta gerekir. **Biz kurmayız:** lisansını kullanıcı onaylamalı. Yoksa kurulum başlamadan `softwareupdate --install-rosetta` komutu söylenir.
- Wine'ın `Z:` (bütün disk) sürücüsü kaldırılır; yalnız `C:` (önek) ve `S:` (veri klasörü) kalır. Bu yanlışlıkla erişimi önler, güvenlik duvarı değildir: Wine içindeki program isterse sistemin dosyalarına yine ulaşabilir.
- Wine temiz ortamla açılır. `TMPDIR` geçirilmez, Wine 9 onunla çöküyor.
- Ekran sürücüsü `null`: pencere açılmaz. Bu ayar olmadan ve ekran yokken sunucu `Failed to create batch mode window` yazıp duruyor.
- Kapanış: RCON'dan `server.save`, `quit`. Son Rust sunucusu da kapanınca `wineserver -k` yalnız bizim önekimiz için çalışır; kullanıcının kendi Wine'ına dokunulmaz.
- Windows sürümü kapanırken `Server Shutting Down` satırını yazmıyor; olağan kapanış son satırdan (`Config Saved`) ya da konsola `quit` yazılmış olmasından anlaşılır.
- Carbon'un Windows paketi kurulur; `winhttp=n,b` ile oyunun yanındaki `winhttp.dll` yüklenir.

### Ne denendi

**Gerçek Mac'te** (31 Aralık 2026, GitHub'ın macos-15 makinesi: Apple Silicon sanal makine, 3 çekirdek, 7 GB; Rosetta hazırdı) servis üzerinden, 1000 metre: Wine'ın ve oyunun inip kurulması 144 sn (Wine'ın payı 54 sn), ilk açılış 182 sn, `SteamServer Connected` geldi, konsol ve sohbet Türkçe harflerle çalıştı, harita karosu geldi, kaydederek kapanış 4,4 sn. Mono çökmesi görülmedi. Sunucu yaklaşık üç dakika açık kaldı; yinelemek için `[rust mac]` (docs/paketleme.md). Mac'te **denenmeyenler:** oyuncunun girmesi, uzun süre açık kalma, büyük dünya, Carbon, iki sunucu, yedek, Intel Mac.

Aynı kod yolu Linux'ta Wine 9.0 ile, gerçek Windows sunucusuyla (2638, 1000 metre) ve servis üzerinden çalıştırıldı:

| Deneme | Sonuç |
|---|---|
| Windows deposunu SteamCMD ile indirme, iptal, sürdürme | çalıştı |
| Açılış, konsol, sohbet, `fps`, yasaklama, harita, önemli yerler | çalıştı |
| Kaydederek kapanış (2,5 sn), geride süreç kalmaması | çalıştı |
| Servis çökünce sunucunun yaşaması, yeniden tanınıp kaydedilerek kapatılması | çalıştı |
| Açıkken yedek, geri dönüş, sıfırlama (126 sn), 12 ayar, yetkililer | çalıştı |
| Carbon'un Windows paketi: kurulum, eklenti derleme, yeniden yükleme, hata satırı | çalıştı |

Bilinmeyenler, önem sırasıyla:

1. Hile korumasının (EAC) sunucu tarafı Wine'da oyuncu kabul ediyor mu? Günlükte hata yok, oyuncuyla denenmedi. Mac'te Rust sunucusunu Wine ile açtığını yazan kimse bulunamadı.
2. Gatekeeper kullanıcının Mac'inde Wine'ı engelliyor mu? GitHub'ın makinesinde engellemedi, ama orada denetimin açık olup olmadığına bakılmadı.

Linux'ta yinelemek için (Wine gerekir):

```bash
SLICE_RUST_WINE=/usr/bin/wine SLICE_RUST_EV=/bos/klasor cargo test -p slice-service --test gercek_rust -- --ignored --nocapture --test-threads 1
```

### Bellek ve açılış süresi

2638 sürümü, 1000 metre, oyuncu yok, 4 çekirdekli Linux makinesi. Wine 9.0'ın kendi süreçleri de sayıldı. Mac'teki tek ölçüm: ilk açılış 182 sn, en çok 1674 MB. O sayı **alt sınırdır**: macOS'un sıkıştırdığı bellek içinde değildir.

| | İlk açılış | Dünya kayıtlıyken | En çok bellek |
|---|---|---|---|
| Linux sunucusu | 63 sn | 22 sn | 2456 MB |
| Windows sunucusu, Wine | 74 sn | 26 sn | 2724 MB (72 MB'ı Wine'ın süreçleri) |

"Hafif açılış" ayarları denendi, **işe yaramadı** (Linux):

| Ayar | İlk açılış | Kayıtlıyken | En çok bellek |
|---|---|---|---|
| hiçbiri | 63 sn | 22 sn | 2456 MB |
| `aimanager.nav_disable true` | 60 sn | 21 sn | 2426 MB |
| o ve `deepsea.enabled`, `server.events`, `bradley.enabled`, `ai.scientist_spawners_enabled` kapalı, `spawn.max_density` ile `min_density` 0 | 62 sn | 21 sn | 2410 MB |

Hepsi birden yaklaşık %2 bellek ve 1 saniye kazandırıyor. Süre dünyanın üretilmesine ve oyun dosyalarının yüklenmesine gidiyor. Asıl kazanç haritanın küçük olması ve dünyanın kayıtlı kalmasıdır.

İşlemci için işe yarayan tek ayar `fps.limit 30`: boşta duran sunucunun kullanımı bir çekirdeğin %65'inden %19'una indi (Linux, 1000 metre). Belleği ve açılışı değiştirmedi. Mac'te her açılışta verilir; kullanıcı konsoldan değiştirirse sunucu açık kaldıkça öyle kalır. Oyuncuyla ve eklentiyle etkisi denenmedi. Wine'da %52'den %24'e indi.

### Bilinen sorunlar

- **Paket imzalı değil.** Homebrew aynı paketi 1 Eylül 2026'da "Gatekeeper denetiminden geçmiyor" diye devre dışı bıraktı. Bizim indirdiğimiz dosyaya macOS karantina işareti koymadığı için açılması beklenir; GitHub'ın Mac'inde açıldı. Engellenirse biz işareti kaldırmayız, kullanıcıya söyleriz. Kullanıcı kurulum ekranında inmesine izin vermeden Wine indirilmez.
- Apple, Rosetta'nın genel desteğini macOS 27 ile bitiriyor (<https://developer.apple.com/news/?id=w5ngl9k2>). macOS 28'de bu yol çalışmayabilir.
- `ROSETTA_ADVERTISE_AVX=1` veriliyor (macOS 15 ve sonrası). Apple'ın belgesinde yok, toplulukta kullanılıyor; gerekip gerekmediği denenmedi.
- `DOTNET_EnableWriteXorExecute=0` veriliyor. .NET'in bu bellek koruması açıkken Oxide'ın eklenti derleyicisi Mac'te işi alır almaz çöküyor ("compiler was closed unexpectedly"); kapatınca derliyor (31 Aralık 2026, gerçek Mac, Wine 11 ve Rosetta). Yalnız Wine içindeki .NET programlarını etkiler. AVX'i gizlemek ve .NET'in AVX'ini kapatmak çare olmadı; .NET'in donanım komutlarını kapatınca derleyici donuyor ve sunucu açılmıyor.
- Mac'te Wine, takılı diskler için kendiliğinden yeni sürücü açabilir; denenmedi.

- Oyunun Mono'su Rosetta altında `Assertion at …x86-codegen.h:410, condition 'offset == (gint32)offset' not met` ile çökebilir. Linux sanal makinesindeki başka bir Unity sunucusunda bildirilmiş (<https://github.com/kanghyunsoon/SSAFESTA-Portfolio/issues/474>). Wine altında burada görülmedi, ama burada Rosetta da yok. Satır günlükte görülürse sunucu kapatılır ve neden Türkçe yazılır.

### Denenmeyen öteki yollar

Bunların hiçbirini biz denemedik; yazılanlar araştırmadır.

- **Mac için sunucu yok.** Steam'de macOS deposu (258553) var ama boş; 258551 Windows, 258552 Linux.
- **Linux sanal makinesi + Apple'ın Intel çevirisi.** Apple'ın Virtualization çatısı, içinde ARM Linux; hazır araç olarak Lima (2.3.2, Apache-2.0). macOS 27'de çeviri sistemin içindedir, Rosetta kurulmaz ("Running Intel Binaries in Linux VMs", developer.apple.com). Yukarıdaki Mono çökmesi tam burada bildirilmiş; Rust sunucusu da Mono kullanır. Bildiren kişi tam x86 QEMU'ya geçerek çözmüş, Lima'nın belgesi o yolu "aşırı yavaş" diye anlatıyor. Çekirdek 6.13 ve sonrası macOS 15'te Rosetta'yı bozuyor (<https://github.com/libracoder/kiri/issues/199>). Ayrıca sanal makine diski, UDP köprüsü ve imzalı yardımcı program ister.
- **box64.** CubeCoders'ın ARM uyumluluk sayfasına göre Rust sunucusu "Starting" adımında takılıyor.
