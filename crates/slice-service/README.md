# slice-service

SliceGame'in arka plan servisi. Paper sunucusu kurar, çalıştırır, izler ve arayüze `slice-proto` ile anlatır. Sözleşme: [`docs/mimari.md`](../../docs/mimari.md).

## Çalıştırma

```bash
cargo run -p slice-service
```

Başka bir veri klasörüyle denemek için `SLICEGAME_HOME` ayarlayın. Servis boş bir port seçer, `service.json` dosyasına yazar ve `ws://127.0.0.1:<port>/v1` adresini dinler. İlk ileti `Hello` ve `token` dosyasının içeriğidir.

Yeni sürüm, çalışan eski sürümün yerine `slice-service --replace` ile geçer (`src/replace.rs`):

- Eskisine `POST /v1/retire` der (`Bearer`; 200 ya da açık sunucuların adlarıyla 409). Bu adres protokolden bağımsızdır, değiştirilmemelidir. Adresi bilmeyen ilk sürümlere kendi protokollerinde sunucular sorulur, sonra süreç kapatılır.
- Açık, kurulan ya da yedeklenen sunucu varsa hiçbir şeye dokunulmaz. `--stop-servers` eklenirse önce hepsi düzgünce kapatılır. İlk sürümler süren yedeği söylemez; o yedek yarım kalır ve sonraki açılışta silinir.
- Eski sayılan: protokolü küçük olan; protokol aynıysa `service.json`'daki `version`'ı küçük olan (x.y.z, sayı olarak). Bu yüzden her pakette kök `Cargo.toml` sürümü artmalıdır.
- Çıkış kodu: 3 açık sunucu var, 4 çalışan servis daha yeni, 1 başka hata (aynı sürümün zaten çalışması da buraya girer).

Ctrl+C ya da SIGTERM gelince önce açık sunucuları `stop` ile kapatır, sonra çıkar. Aynı veri klasöründe ikinci bir servis açılmaz.

```
<veri klasörü>/
  token, service.json, service.lock
  java/<ana sürüm>/              Adoptium'dan indirilen Java
  backups/<id>/
    <yedek>.zip, .json, .png     yedek, bilgisi, resmi
    plan.json                    otomatik yedek planı
  dokular/<sürüm>/               kullanıcı isterse inen blok dokuları, silinebilir
  kurallar/<sürüm>/              tohum haritası için dünya kuralları, silinebilir
  tohum/                         tohumdan çizilmiş karolar, silinebilir
  yuzler/                        oyuncu yüzleri, silinebilir
  esyalar/                       eşya simgeleri, silinebilir
  modrinth/                      tanınan dosyalar ve küçültülmüş simgeler, silinebilir
  servers/<id>/
    slice.json                   kayıt
    slice-eklenti/               inmekte olan ya da kapanışı bekleyen eklentiler
    slice-harita/                çizilmiş karolar, silinebilir
    slice-calisan.json           süreç açıkken numarası
    server.jar, server.properties, eula.txt, ...
```

## Davranış

- **Sürüm:** Sürüm istenmezse `STABLE` yapısı olan en yeni Paper kurulur; bu, Minecraft'ın en yeni sürümünden geride olabilir. Sürüm açıkça istenir ve kararlı yapısı yoksa en yeni deneme yapısı kurulur, konsola uyarı düşer.
- **Java:** Ana sürüm Mojang'ın sürüm bilgisinden okunur ve birebir aranır: önce `java/`, sonra `JAVA_HOME` ve `PATH`, yoksa indirilir.
- **EULA:** `eula.txt` yalnızca `AcceptEula` ile yazılır.
- **Kurulum:** Hata ve iptal `Failed` olur, `Start` baştan dener. Jar en son değiştiği için yarıda kalan güncelleme eski sürümü bozmaz.
- **Güncelleme:** `Update` seçilen Minecraft sürümüne, seçilmediyse en yeni kararlıya geçirir. Şimdiki sürümden eskisi reddedilir. En yeni kararlı şimdikinden eskiyse aynı sürümün en yeni yapısı kurulur. Önce yedek alır, alamazsa güncellemez; zaten günceldeyse yedek de almaz.
- **Eksik dosya:** Dosyaları eksilmiş sunucu başlatılınca aynı yapı yeniden kurulur, sürüm değişmez.
- **Ayar:** `Configure` hemen kaydedilir, `server.properties` dosyasına ve belleğe sonraki açılışta yansır.
- **Silme:** `Delete` yalnızca kapalı sunucuda ve ad birebir tutunca çalışır. Klasör önce `.siliniyor-...` adına taşınır, sonra silinir. Sembolik bağlar izlenmez; sunucu klasörünün kendisi bağ ise silinmez.
- **Bellek:** `memory_mb`, Java yığınının sınırıdır (`-Xmx`). Süreç toplamda bundan biraz fazlasını kullanır.
- **Oyuncular:** Konum, dünya ve can 2 saniyede bir, kalanı 10 saniyede bir okunur. Bağlı arayüz yokken sorulmaz.
- **Envanter yuvaları:** 0–35 çanta, 100–103 zırh (ayak, bacak, gövde, baş), -106 ikinci el.
- **Servis çökerse** oyun sunucusu arkada açık kalır. Yeni servis bunu `Crashed` olarak bildirir. `Start` eski süreci kapatıp yenisini açar, `Stop` yalnızca kapatır.

## Harita

`src/map.rs`, karoları `slice-mcmap`'e çizdirir. Karo isteği `Authorization: Bearer <token>` ister, yoksa 401 döner.

- Dünya henüz yoksa `Map.area` `None`, karo 404 olur. Dünya oluşunca bütün karolar `Event::Tiles` ile duyurulur.
- Arayüz bağlıyken, haritası sorulmuş açık sunucunun dosyalarına 3 saniyede bir bakılır. Sunucu kapanınca son kayıt için bir kez daha bakılır.
- `Ask::Map` gelince o dünyanın karoları arka planda, tek iş parçacığıyla ve yakından uzağa çizilir; uzak zoom istendiğinde altı hazır olur. Bakan kalmayınca durur.
- Yakın karolar (zoom 0–2) aynı anda en çok üç, uzaklar tek tek çizilir. Uzak bir karo yakınları bekletmez.

### 3B parçalar

- `/v1/servers/{server}/worlds/{world}/solid/{x}/{z}.bin`: 32×32 blok, biçimi `slice_proto::solid`. `/v1/servers/{server}/atlas.png`: parçaların dokusu. İkisi de `Bearer` ister. Orada bitmiş chunk yoksa 404.
- Parçayı `slice-mcmap` örer (sentetik dünyada ortalama 23 ms, 240 KB). Aynı anda en çok üç parça örülür; karolarla sırası ayrıdır.
- Örülenler bellekte tutulur: en çok 128 MB, arayüz kapanınca boşalır. `Map::stamp` değişince parça eskimiş sayılır.
- Yer altındaki ya da çatı altındaki değişiklik kuşbakışı karoyu değiştirmez. Bu yüzden her yenilemede, istenmiş parçalardan eskiyenler yeniden örülüp eskisiyle karşılaştırılır; farklıysa zoom 0 karosu `Event::Tiles` ile duyurulur. Bir seferde en çok 16 parça, son istenenler önce.
- `/v1/servers/{server}/worlds/{world}/far/{x}/{z}.bin`: ufuk için 128×128 blokluk kaba parça, biçimi aynı. `x` ve `z` zoom 0 karosununki; o karo değişince bu da eskir. Aynı sırayı ve belleği kullanır.
- `/v1/servers/{server}/worlds/{world}/close/{x}/{z}.png`: 32×32 blokluk yakın karo, 512×512 PNG. Özgün dokular inmemişse 404. Zoom 0 karosu değişince içindeki 4×4 yakın karo da eskir.
- `Ask::Places` ilk soruda bütün dünyayı okur, bağlantıdaki öteki istekleri bekletmez.

### Tohum haritası

`src/seedmap.rs`, `/v1/servers/{server}/worlds/{world}/seed/{zoom}/{x}/{z}.png` (`Bearer`). Gezilmemiş yerler sürüm ve tohumdan hesaplanır, sunucu kapalıyken de. Gerekçe: [`docs/tohum.md`](../../docs/tohum.md).

- `MapInfo.seeded` hazır olunca `true` olur. Bütün sürümlerde üç boyut da vardır, yalnızca 1.18 ve 1.18.1'in Nether ve End'i eksiktir; `level-type` normal, geniş biyom ya da amplified. Hiç açılmamış sunucuda `level-seed` yazılıysa o kullanılır.
- **Kurallar** 1.17 ve öncesinde kodumuzdadır, hazırlık gerekmez. 1.18'den beri ilk `Ask::Map`'te, oyunun veri üreticisi (`net.minecraft.data.Main`) en düşük öncelikle bir kez çalıştırılır; sunucu açılmaz, EULA gerekmez. Mojang'ın jar'ı bir sunucuda varsa ondan alınır, yoksa iner ve sonra silinir. Kalan `kurallar/<sürüm>/` 4–9 MB'tır. Burada yaklaşık 20 sn sürdü. Olmazsa on dakika yeniden denenmez.
- **Karolar** yalnızca istenince, en düşük öncelikli en çok iki iş parçacığında çizilir (burada 0,06–0,15 sn). İstek kesilirse çizim de durur. `tohum/` altında saklanır, 256 MB aşılınca en eskiler silinir. Sürümümüz, tohum ya da dokular değişince yeniden çizilir.
- **3B:** ana dünyada hazırsa `solid` ve `far` adresleri gezilmemiş yerleri de doldurur; kayıtlı chunk'lar gerçektir, kalanı tahmindir (burada yakın 11 ms, uzak 30 ms). Böyle yerde artık 404 yerine parça gelir. Bu parçalar düşük öncelikle örülür, istek kesilirse yarıda bırakılır ve saklanmaz. Nether ve End'de yalnızca gerçek parça vardır.
- `Ask::Places` hesaplanan yapıları da verir (`guess: true`); aynı türden kayıtlı bir yapıya 3 chunk'tan yakın olan elenir. Kenarı 16.384 bloğu geçen alanda ya da 20 sn'yi aşınca yalnızca kayıtlılar gelir. 16.000 blokluk alan burada ilk seferde 3 sn sürdü.
- Mod ve veri paketinin değiştirdiği arazi hesaba katılmaz.

### Haritanın tazeliği ve `save-all`

Harita diskten okunur. 26.3'ün kodunda aynı chunk en erken 10 sn'de bir yazılır; `save-all` bu beklemeyi kaldırır ve yalnız değişen chunk'ları yazar. Paper değişen chunk'ları varsayılan olarak yaklaşık beş dakikada bir yazar.

Arayüz haritaya **yakından** bakarken (3B ya da zoom 0–1) 15 sn'de bir `GET /v1/servers/{server}/look` ister. Son 40 sn'de istenmişse dünya dosyalarına 3 sn yerine saniyede bir bakılır; bakmak uzun sürüyorsa zamanın en çok beşte biri kadar, ama 3 sn'den seyrek değil.

`save-all` iki dakikada bir yollanır. Koşulların hepsi aranır:

- son beş dakikada haritaya bakılmış ve arayüz hâlâ bağlı,
- en az bir oyuncu var (yoksa dünya pek değişmez),
- son okunan TPS 18'in altında değil,
- kimse `save-off` yazmamış; yazdıysa büyük olasılıkla yedek alıyordur ve kopyalanan dünyaya yazmak yedeği bozar.

Yakından bakılıyorsa ve sürüm 1.13 ya da yenisiyse aralık 1 sn'ye kadar iner. Kayıt uzun sürerse süresinin 20 katı kadar beklenir (en çok 120 sn), TPS 19,5'in altındaysa üç kat seyrekleşir. 1.21.9'dan beri sık kayıt yönetim protokolüyle istenir (`Instance::quiet_save`); 26.3'ün kodunda bu yol yalnızca günlüğe yazar, sohbete yazmaz. Protokol yoksa konsoldan `save-all`, ama yalnızca **sohbete düşmeyecekse**: oyun `save-all`'ın sonucunu çevrimiçi yetkililere de yazar ("[Server: Saved the game]"). Çevrimiçi yetkili varsa ve `broadcast-console-to-ops` açıksa iki dakikalık aralık kalır. Kullanıcının ayarına dokunulmaz.

**Canlı bloklar:** `Maps::live_blocks` oyunun içinden gelen değişiklikleri diski beklemeden haritaya koyar ve duyurur; en çok saniyede sekiz haber, sonuncusu hep gider. Haberde değişen parçalar tek tek yazar (`Tile.zoom` 255). Uzak zoom'lar en çok 3 sn'de bir duyurulur. Harita hiç açılmadıysa son 50.000 blok bekletilir. Sunucu kapanınca ya da akış kesilince `live_end`.

Eskiyen 3B parçalar bir bakışta en çok yarım saniye örülür, en uzun süredir örülmeyen önce: oyun durmadan yazsa da sıra hepsine gelir.

Gerçek sunucuda uçtan uca süre: `cargo run --release -p slice-service --example gecikme -- <sunucu> <overworld|nether|end> <x> <y> <z>`. Orada blok koyup kırar.

`flush` kullanılmaz, çünkü sunucuyu bütün yazma bitene kadar durdurur. Gerçek sunucuda TPS etkisi ölçülmedi.

### Tohum

- `NewServer.seed` sunucu kurulurken `server.properties` içindeki `level-seed` satırına yazılır. Oyun bunu yalnızca dünyayı kurarken okur; metin de olabilir (en çok 100 karakter).
- `Server.seed` dünyanın gerçek tohumudur. Sunucu açılınca konsola `seed` yazılarak öğrenilir, `slice.json` içinde saklanır. Sunucu kapalıyken dünya dosyasından okunur: 26.x'te `data/minecraft/world_gen_settings.dat`, daha eskilerde `level.dat`.
- SliceGame 0.1'in arazi üretiminden kalan `slice-uretim.json` varsa, içindeki chunk'lar sunucu açılınca `forceload remove` ile bırakılır ve dosya silinir (`src/leftover.rs`). Araziyi artık oyuna ürettirmeyiz, gerekçesi [`docs/tohum.md`](../../docs/tohum.md).
- Dünya yokken `None`'dır; dünya silinip yeniden kurulursa yeniden öğrenilir.

## Sunucu türleri

`src/software.rs`. Kaynaklar: [`docs/turler.md`](../../docs/turler.md).

- **Kurulum** `slice-kurulum/` içinde hazırlanır, dosyalar tamamsa yerine geçer. Forge, NeoForge ve Fabric kendi kurucularıyla kurulur; kurucunun özeti maven'daki `.sha256`'dan, yoksa `.sha1`'den doğrulanır. Kurucu 5 dakika susarsa ya da 40 dakikayı aşarsa durdurulur.
- **Güncellemede** Forge, NeoForge ve Fabric'in `libraries` klasörü tümüyle değişir. `user_jvm_args.txt` korunur.
- **Başlatma:** Forge ve NeoForge kurucunun yazdığı `unix_args.txt` ya da `win_args.txt` ile açılır, 1.16.5 düz jar ile. `memory_mb`, `user_jvm_args.txt` içindeki `-Xmx`'ten üstündür.
- **Sürümler** kaynaktan gelir ve yarım saat saklanır. Başlangıç: Vanilla 1.2.5 (öncesinde Mojang sunucu dosyası vermiyor), Paper 1.7.10, Forge 1.6.1, Fabric 1.14, NeoForge 1.20.1. Çalışmayacağı bilinenler gizlidir: Forge 1.5.2 (ilk açılışta indirdiği kütüphaneler artık yok), 1.7.2 (Java 8'de çöker) ve 1.16.4 (Java 8u321'den beri açılmaz; 1.16.5 açılır).
- **Eski Forge kurucusu** dosya sunucusunun geç yanıtını beklemez. 1.16.5 ve öncesinde kütüphane sayısı arttıkça yeniden denenir, sonunda jar'ın istediği bütün kütüphaneler yerinde mi diye bakılır.
- **TPS:** Paper `tps`, Forge `forge tps`, NeoForge `neoforge tps`; Vanilla ve Fabric'te `tick query` ile ortalama tick süresinden hesaplanır, 1.20.3 öncesinde bilinmez.
- **Modlar** `mods/` klasöründedir ve Modrinth'te yükleyiciye göre aranır. Yalnız oyuncunun bilgisayarında çalışanlar gösterilmez. Sürüm değişince uymayan modlar silinmez, konsola adlarıyla yazılır.

### Konsol seli

Takılan sunucu aynı satırı durmadan yazabilir; Paper 1.8.8 `save-all flush` ile 66 saniyede 38 milyon satır ve 3 GB günlük yazdı. `src/flood.rs` aynı satırın saniyede 50'den, bütün satırların 5000'den fazlasını servise almadan sayar, on saniyede bir tek uyarı gösterir. Saniyede 10.000 satır atlanınca okumaya ara verilir: boru dolunca sunucu da bekler, `latest.log` yavaş büyür. Bu, günlüğün büyümesini durdurmaz.

### Eski sürümler

`src/oldest.rs`. Metinler sunucu dosyalarının kendisinden okundu.

- **Log4Shell:** 1.7 – 1.18 arası sunucu, Mojang'ın önlemi olmadan açılmaz. 1.7 – 1.16.5 için Mojang'ın log4j ayar dosyası sunucu klasörüne iner (SHA-1'i her açılışta denetlenir), 1.17 – 1.18 için `-Dlog4j2.formatMsgNoLookups=true` verilir. Paper 1.8.8'den beri düzeltilmiş log4j ile geldiği için kendi ayarını kullanır. Paper 1.7.10'un sınıfları başka adlarla paketlendiği için Mojang'ın dosyası onu susturur; aynı süzgeç, kendi konsol düzeniyle bizim dosyamızdadır (`src/log4j2_paper_1710.xml`).
- **EULA:** 1.7.9 ve öncesi ile Paper 1.7.10 kendisi sormaz. Servis yine sorar, onaysız başlatmaz.
- **Konsol:** 1.6 ve öncesi `2013-07-01 12:00:00 [INFO] ...` biçiminde, hata çıkışına yazar. 1.12 ve öncesinin yanıtları içeride bugünkü biçime çevrilir; kullanıcı satırı özgün hâliyle görür.
- **Yok:** 1.12 ve öncesinde oyuncunun yeri, canı ve eşyaları sorulamaz (`None`). 1.4.2'den önce gamerule yoktur. Zorluk komutla sorulmaz, dosyadan okunur; değişikliği hem komutla yollanır hem dosyaya yazılır. Oyun 3 sn içinde onaylamazsa (1.4.7 susar, 1.2.5 tanımaz) hata sayılmaz, `restart` döner. Onaylanmayan gamerule yeniden sorularak doğrulanır. Yedekte `flush` istenmez; Paper 1.8.8'de uzayıp gidiyordu. `tick query` 1.12 ve öncesine hiç sorulmaz.
- **Dosyalar:** izin listesi 1.7.5'e kadar `white-list.txt`; oyun kipi ve zorluk 1.13'e kadar sayıyla yazılır; tohum 1.15'e kadar `RandomSeed`.
- **Java:** kaynak söylemiyorsa (1.6) 8.

## İzin listesi

`src/allow.rs`. Doğrusu oyunun kendi dosyalarındadır: `server.properties` içindeki `white-list` ve `whitelist.json`.

- Kurulumda `white-list` açıkça yazılır. Satır yoksa oyunun varsayılanı bildirilir: Minecraft 26.3 ve sonrasında açık, öncesinde kapalı. Var olan sunucunun ayarı kendiliğinden değiştirilmez.
- Açık sunucuda `whitelist` komutları kullanılır. Kapalıda dosya değişir; oyuncunun kimliği Mojang'dan sorulur ve yalnızca ad gönderilir. `online-mode=false` ise kimlik oyunun yaptığı gibi addan hesaplanır.
- Kapıdan dönen oyuncu `Event::Knock` ile duyurulur, aynı ad için 30 saniyede en çok bir kez. Red iletisi `spigot.yml`'de değiştirilmişse tanınmaz.

## Oyuncular, yetkililer, yasaklar

- **Hız:** Çantasına bakılan oyuncudan yalnızca `playerGameType`, `equipment` (1.21.5'ten beri) ve `Inventory` sorulur; yanıt 0,7 sn'den yeniyse yeniden sorulmaz. Oyun kipi değişince konsol satırından hemen öğrenilir. Yer, yön ve can 2 sn'de, açlık ve seviye 10 sn'de, tam döküm 60 sn'de bir sorulur: bilinen tarifler yüzünden tam döküm onlarca KB'dir ve oyunun günlük dosyasına da yazılır. TPS 15'in altındaysa sorular üç kat seyrekleşir.
- **Yetkililer:** `ops.json`; 4. seviye `Owner`, 3. seviye `Moderator`. 1 ve 2. seviye gösterilmez. Açık sunucuda `op` hep `op-permission-level`'ı verir. Başka seviyeyi 1.21.9'dan beri yönetim protokolü hemen verir; protokol yoksa istek `slice-yetkiler.json`'da bekler, sonraki açılıştan önce yazılır ve istek bunu söyleyen bir hatayla döner. 1.7.5 ve öncesinde seviye yoktur.
- **Yasaklar:** Açıkken `ban`/`pardon`, kapalıyken `banned-players.json` (eskilerde `.txt`). Paper'da `minecraft:` önekiyle yazılır; eklentiler aynı adlı komutu değiştirebiliyor.
- **İşlem geçmişi:** `deeds.rs`, iki oyun için ortak; `slice-islemler.json`, son 500. Minecraft'ta oyunun konsol satırından okunur (`told.rs`), bu yüzden oyunda yapılan da görünür. Eklentilerin kendi komutlarının satırları tanınmaz.

## Yönetim protokolü

Minecraft 1.21.9'dan beri oyunun kendi yönetim kapısı var (`manage.rs`). Servis onu her açılışta `127.0.0.1`'de boş bir portta, 40 karakterlik rastgele sırla açar; `server.properties`'e yazar, kendi kopyasını `slice-yonetim.json`'da tutar. Bu bilgisayardaki başka bir program ancak o dosyaları okuyabiliyorsa bağlanabilir.

- Kullanıcı bu ayarları değiştirmişse dokunulmaz: kapatmışsa kapalı kalır, TLS'li ya da başka adresteyse bağlanılmaz.
- Bağlanılamazsa istek sessizce konsol yoluna geçer, 30 sn yeniden denenmez.
- `Instance::quiet_save`: `save-all` yazmadan kayıt. Protokol `save-off`'u çiğnediği için önce kaydın açık olduğu sorulur. Oyun her kayıtta günlük dosyasına yine bir satır yazar; konsolda gösterilmez.
- Oyuncunun envanteri ve yeri bu protokolde yoktur.

## Arkadaşını çağır

`card.rs` ev adresini, `igd.rs` modemle konuşmayı, `gate.rs` kapının ne zaman açık olacağını bilir. Davranış ve güvenlik: `docs/davet.md`. Açılan kapılar `<veri klasörü>/kapilar.json`'da yazılıdır.

## Dosyalar

`filework.rs` işleri yapar, `filepath.rs` neye ulaşılabileceğini, `filetext.rs` metnin nasıl gösterileceğini, `filetrash.rs` çöpü bilir.

- **Yol:** Her klasörün içindekilerle harfi harfine karşılaştırılarak bulunur; kısa Windows adları ve harf farkı kuralı atlatamaz. Bağdan geçilmez. `slice` ile başlayan kayıtlarımız (içlerinde şifreler var) ve Rust'ın ortak oyun dosyalarına giden bağlar görünmez.
- **Metin:** En çok 1 MB, UTF-8. Satır sonları ve dosya izinleri korunur. RCON ve yönetim protokolü şifresi `(gizli)` görünür, dokunulmazsa kaydederken gerçeği kalır. Son okunan hâl tutmuyorsa yazılmaz. JSON, TOML ve YAML bozuksa yazılır ama uyarılır.
- **Açık sunucuda** dünya, veritabanı ve `.jar` dosyalarına dokunulmaz; `datapacks` ve `serverconfig` serbesttir. `eula.txt` hiçbir zaman buradan değişmez.
- **Çöp:** `slice-cop/`. Silinen ve kaydedilen dosyanın eski hâli (dosya başına 10) durur. Toplam 5 GB'ı aşınca en eskiler kalıcı silinir. Yedeğe girmez, yedeğe dönünce korunur.
- **Zip:** Yanında yeni bir klasöre açılır. Dışarı çıkan yol, bağ, şifre ya da geçersiz ad varsa hiçbir şey açılmaz.

## Oyun ayarları

`src/rules.rs`.

- Açık sunucuda `gamerule` ve `difficulty` komutlarıyla okunur ve hemen değişir. Sorularımız konsolda görünmez, kullanıcının değişikliği görünür.
- Kural adının yeni (`keep_inventory`) mi eski (`keepInventory`) mi olduğu oyuna sorulur ve hatırlanır; sürümden tahmin edilmez.
- Oyun kipi, uçma ve görüş uzaklığı `server.properties` içindedir. PvP ve canavarlar da gamerule'u olmayan sürümlerde oradadır. Açık oyun bu dosyayı kendi belleğinden baştan yazabildiği için değişiklik `slice-oyun.json`'da bekler, süreç bitince dosyaya geçer; o ana kadar `restart` doğrudur.
- Kapalı sunucuda gamerule'ların son bilinen hâli gösterilir, hiç okunmadıysa `None` kalır ve değiştirilemez.

## Yedekler

Dosya işleri `src/backup.rs`, iş akışı `src/work.rs`, kaydı durdurma `src/hold.rs` içindedir.

- Oyun "kaydettim" dedikten sonra bölge dosyalarının durulması beklenir (`src/settle.rs`): 1.12 ve öncesi chunk'ları sonradan, ayrı bir iş parçacığında yazar. Başlıkları 3 sn (yenilerde 0,5 sn) değişmezse kopyalanır. Hiç bölge dosyası yoksa ya da yazma 5 dakikada bitmezse yedek alınmaz, neden söylenir.
- **Açık sunucu:** `save-off` → `save-all flush` → kopya → `save-on`. Hata, iptal ve kapanışta da `save-on` yazılır, yanıt gelene kadar yinelenir. Kaydı kullanıcı kapattıysa kapalı bırakılır.
- **Tutarlılık:** Kopya sürerken kayıt açılırsa, `save-all` yazılırsa ya da sunucu kapanırsa yedek geçersiz sayılır ve silinir.
- **Servis yedek sırasında çökerse** oyunun konsoluna bir daha ulaşılamaz, bu yüzden kayıt uzaktan açılamaz. Yeni servis bunu `Crashed` nedeninde yazar. Yeniden başlatmak Linux'ta dünyayı kaydederek kapatır; Windows'ta süreç zorla kapandığı için son yedekten sonrası kaybolur.
- **Dosya:** Yarım yedek `.yarim-` adıyla yazılır, bütün içeriği okunup CRC'si denetlenince yerine taşınır. Bölge dosyaları yeniden sıkıştırılmaz. İçinde sembolik bağ olan sunucu yedeklenmez, hata verir.
- **Yer:** Başlamadan önce dosyaların sıkışmamış boyutu artı 64 MB boş yer aranır. Geri dönüşte yedeğin açılmış hâli ile şimdiki sunucunun toplamı aranır.
- **Geri dönüş:** Yedek `servers/.donus-<id>` klasörüne açılır, sürümü hazırlanır, şimdiki hâl yedeklenir, sonra iki yeniden adlandırmayla yer değiştirir. Arada kesilirse açılışta eski hâl geri konur. EULA onayı, günlükler ve kütüphaneler şimdiki sunucudan kalır. Yedekteki port başka sunucudaysa şimdiki port korunur.
- **Plan:** Varsayılan 6 saatte bir, 8 yedek. Koşullar: sunucu en az 10 dakikadır açık, son yedekten (hangisi olursa) beri biri oynamış ve süre dolmuş. Başarısız olursa 30 dakika sonra yeniden denenir. Fazla `Scheduled` yedekler yeni yedek alınınca silinir, plan değişince değil.
- **Resim:** 384×256 blok, 1536×1024 PNG. Ortası önce ana dünyadaki bir oyuncu, sonra başka dünyadaki, hiçbiri yoksa (0, 0); orası çizilmemişse en yakın karo.

## Planlı yeniden başlatma

`restart.rs`. Saniyede bir bakılır; saatler bu bilgisayarın saatidir, takvim sıfırlamanınkiyle aynı kodu kullanır.

- **Kaçan atlanır.** Servis kapalıyken ya da bilgisayar uyurken geçen saat sonradan yapılmaz. Kapalı sunucu açılmaz. `RestartIn` servisle birlikte unutulur.
- **Beklenen işler:** yedek, eklenti değişikliği, sıfırlama, Rust'ta ortak dosyaların kurulumu. İş bitince oyunculara yeniden bir dakika tanınır; o arada `restart_at_ms` geçmişte kalır.
- **Kullanıcı kapatırsa** ya da sunucu çökerse sayım düşer, o seferki atlanır.
- **Duyuru:** `warn` dakikalarında, sonra 10, 5, 3, 2, 1 saniye kala. Minecraft'ta `tellraw` (1.7.2 öncesinde `say`), son on saniyede ekranda sayı (1.8'den beri). Oyuncu yokken yazılmaz, yalnız konsolda "Duyuru:" görünür. Metin JSON olarak gider, içindeki `@a` işlemez. Rust'ta `say`.
- Kullanıcı "{dakika} dakika" da yazabilir, yalnız "{dakika}" da; bir dakikanın altında ikisi de "10 saniye" olur.
- Denenen: gerçek Rust sunucusu (duyuru, kayıt, kapanış, açılış). Minecraft'ta sahte sunucuyla; `title` yanıtlarının metni oyunun dil dosyasından (1.8.9, 1.12.2, 1.20.4, 26.3). **Gerçek Minecraft sunucusunda ve oyuncuyla denenmedi.**

## Ölçüm geçmişi ve uyarılar

`gauge.rs` ölçer ve uyarır, `past.rs` saklar.

- **Dosya:** sunucu klasöründe `slice-olcum.bin`, dakikada 28 baytlık bir kayıt, yedi gün (en çok ~320 KB). Her kaydın özeti vardır; yarım kalan ya da bozulan atlanır. Yedeğe girmez, yedeğe dönünce şimdikinden kalır.
- **Arayüz kapalıyken** bellek ve işlemci süreçten okunur, hız dakikada bir sorulur (Minecraft'ta `tps`, Rust'ta `serverinfo`). Uyarı eşiğine yaklaşınca on saniyede bir.
- **720 noktaya indirirken** hızın en düşüğü, ötekilerin en yükseği kalır. Sunucu kapalıyken nokta yoktur, çizgi orada kesilmelidir.
- **Uyarı:** eşik `after_seconds` boyunca aşılı kalırsa. Bitmesi için hızın eşiği en az %5 (en az 0,5) geçmesi ya da belleğin %5 altına inmesi ve yine o kadar sürmesi gerekir. Açılışın ilk dakikasında ve hız bilinmiyorken yeni uyarı verilmez. Sunucu kapanınca uyarı haber verilmeden biter.

## Eklentiler

Modrinth işleri `src/modrinth.rs`, dosyalar `src/plugins.rs`, istekler `src/plugwork.rs` içindedir. Kurallar: [`docs/eklentiler.md`](../../docs/eklentiler.md).

- **Liste** hemen gelir, ağ beklemez. Modrinth'ten yeni bir şey öğrenilirse ardından `Event::Plugins` yollanır. Yeni sürüm bilgisi bir saat saklanır.
- **Kurulum** yalnızca daha önce `PluginOffer` ile gösterilmiş öneriyi, gösterildiği hâliyle kurar. Servis yeniden açıldıysa öneri yeniden istenmelidir.
- **Dosya** `slice-eklenti/` içine iner; boyutu, SHA-512'si ve içinde `plugin.yml` ya da `paper-plugin.yml` olduğu doğrulanınca `plugins/`'e taşınır. Aynı adı taşıyan başka bir dosya ezilmez.
- **Değişiklikler** önce `sira.json` dosyasına yazılır. Dosya kilitliyse ya da servis yarıda ölürse sunucu kapanınca ya da servis açılınca tamamlanır.
- **Güncelleme** yeni bir zorunlu eklenti gerektiriyorsa yapılmaz; kullanıcı onu görüp onaylasın diye yeniden kurması istenir. Kurulu bir eklentinin üstüne kurmak da güncelleme sayılır ve yedek alır.
- **Gizlilik:** Modrinth'e arama metni, Minecraft sürümü, proje ve sürüm kimlikleri ile jar'ların SHA-512 özetleri gider. Elle konan jar'ların özetleri de buna dahildir.
- **İstek sınırı** dolunca süre bitene kadar hiç istek gönderilmez, kullanıcıya kaç saniye kaldığı söylenir.

## Zararlar

Çözümleme `src/harm.rs`, istekler `src/harmwork.rs` içindedir. Kurallar: [`docs/zararlar.md`](../../docs/zararlar.md).

- **Kaydedici:** CoreProtect bizden kurulurken, daha önce hiç çalışmamışsa `config.yml` yalnızca `database-type: sqlite` satırıyla oluşturulur. Kalan ayarları ilk açılışta CoreProtect'in tamamladığı varsayılmadı ve denenmedi. DuckDB ile çalışmış kurulumun ayarına dokunulmaz, nedeni `Broken` ile söylenir.
- **Okuma:** Veritabanı salt okunur açılır, oyunun yazmasını engellemez. Son 30 günün en yeni bir milyon kaydına bakılır; bu sınırda bir okuma yaklaşık 5 saniye sürdü (üç milyon satırlık yapay kayıt, bulut makinesi).
- **Sahiplik:** Kırılan bloğun sahibi, o yere geri alınmamış son bloğu koyan oyuncudur. Arada başka biri kırdıysa sahip kalmaz.
- **Nedenler:** TNT, creeper, ateş, lav ve patlama gibi zararlar gösterilir. Piston, su ve yaprak dökülmesi gibi sıradan olaylar sayılmaz.
- **Sandık:** Kişinin aynı sandığa son 30 günde koyduğu, aldığından düşülür. Sandığın yeri CoreProtect'in yazdığı yerdir; çift sandığın öteki yarısını başkası koyduysa sahip yanlış çıkabilir.
- **Olay:** En çok 16 blok ve 10 dakika arayla olan zararlar birleşir, tek olay 96 bloktan geniş olmaz.
- **Durum:** Kayıtların %80'i geri alınmışsa zarar geri alınmış sayılır.
- **Geri alma:** Komut yalnız olaydaki adları, zamanı (3 saniye payla) ve kutuyu kapsar. O kişilerin aynı anda aynı kutuya koydukları da geri alınır. Komut ve CoreProtect'in yanıtları konsolda görünür. Bitince kayıtlar en çok 20 saniye izlenir, değişmezse hata verilir.
- **Resim:** Adımların hepsi ilk istekte birlikte çizilir; son iki olayınki bellekte tutulur. `now.png` önce dünyayı diske yazdırır, en çok 10 saniyede bir.

## Oyuncu yüzleri

`src/faces.rs`, `/v1/faces/{ad}.png` (`Bearer`). 8×8 PNG: yüz ve üstünde şapka; büyütmek arayüzün işidir.

- Oyundaki oyuncunun kimliği konsoldan bilinir, değilse adıyla Mojang'a sorulur. Görünüm dosyasından yalnızca yüz `yuzler/<kimlik>.png` olarak saklanır, günde bir yenilenir. Mojang'a oyuncunun adı ya da kimliği gider; oyun da aynısını yapar.
- 404: hesap yok, görünüm ayarlanmamış, oyuncu çevrimdışı kipteki sunucuda ya da Mojang'a ulaşılamıyor. Ulaşılamıyorsa varsa eski yüz verilir ve bir dakika yeniden sorulmaz.

## Eşya simgeleri

`src/items.rs`. [Minecraft Item Gallery](https://mcitemgallery.com/docs)'den ilk istekte iner. Bulunamayan ad bir gün, yanıt vermeyen site bir dakika yeniden sorulmaz. Yalnızca eşya adı gönderilir.

## Özgün dokular

`src/textures.rs`. Yalnızca `Ask::GetTextures` gelince iner; dokular Mojang'ındır, hiçbir yere yüklenmez.

- Sunucunun sürümüne ait `client.jar` Mojang'dan iner (26.3'te 41 MB), boyutu ve SHA-1'i doğrulanır, gerekenler çıkarılınca silinir.
- Çıkarılanlar: `assets/minecraft/` altında `textures/block` (1.12 ve öncesinde `blocks`), `textures/colormap`, `models/block`, `blockstates` (26.3'te yaklaşık 3 MB). 1.5'te jar'ın kökünden `textures/blocks` ve `misc/grasscolor.png`, `misc/foliagecolor.png`. 1.5'ten önce dokular tek resimdedir, kullanılamaz: `Textures` her zaman nedenini söyleyen `Failed` döner. Alt klasör ve beklenmeyen ad atlanır; dosya başına 1 MB, toplam 64 MB sınırı vardır.
- Yeri: `<veri klasörü>/dokular/<sürüm>/`. Aynı sürümdeki sunucular paylaşır, haber hepsine gider. Yarıda kesilen indirme servis açılırken silinir.
- Dokular inince 2B karolar, 3B parçalar ve `atlas.png` onlarla çizilir. Önce bütün karolar `Event::Tiles` ile duyurulur, sonra `Textures::Ready` gelir. Eldeki 3B parçalar eski atlasa göredir; atlas ve parçalar birlikte yeniden istenmelidir. Sürüm değişince yeni sürümün dokuları yoksa düz renklere dönülür.

### Mod dokuları

`src/modtex.rs`. Fabric, Forge ve NeoForge sunucusunun `mods/` klasöründeki jar'lardan okunur; hiçbir şey inmez. Oyunun dokuları inmemişse kullanılmaz.

- Yalnızca `assets/<ad alanı>/` altındaki `textures/block`, `blockstates` ve `models` (`models/item` dışında) çıkarılır. Yeri `dokular/mod-<jar'ın SHA-1'i>/`; bir jar bir kez açılır, aynı mod sunucular arasında paylaşılır.
- Dosya başına 4 MB (aşan atlanır), jar başına çıkarılan 64 MB ve 20.000 dosya (aşan jar hiç kullanılmaz). `..`, büyük harf ve Windows'un aygıt adları alınmaz.
- `Ask::Map` gelince ve harita tazelenirken jar'ların zamanına ve boyutuna bakılır; değiştiyse karolar ve `Textures::Ready` yeniden duyurulur.
- Jar içindeki jar'lara bakılmaz. Silinen modların klasörü kendiliğinden temizlenmez.

## Rust sunucusu

Dosyalar: `steam.rs` (SteamCMD), `facepunch.rs` (kurulum, istekler), `rustrun.rs` (açma, kapama, konsol), `rcon.rs`, `rusttrack.rs` (düzenli sorular), `rustsave.rs` (yedek, güncelleme), `rustmaps.rs` (harita). Bulgular ve gerekçeler docs/rust.md'de.

Gerçek sunucuyla deneme elle çalıştırılır, 6 GB yer ister:

```bash
SLICE_RUST_EV=/bos/klasor cargo test -p slice-service --test gercek_rust -- --ignored --nocapture --test-threads 1
```

## Testler

```bash
cargo test -p slice-service
```

Uçtan uca testler gerçek Minecraft çalıştırmaz. `examples/fake_paper.rs` Paper'ın konsol biçimini taklit eder, indirmeler yerel bir sunucudan gelir.

Gerçek Paper denemesi ayrıdır ve elle çalıştırılır. İnternetten indirir ve Minecraft EULA'sını (https://aka.ms/MinecraftEULA) sizin onaylamanızı ister:

```bash
SLICE_EULA_ONAY=evet cargo test -p slice-service --test gercek_paper -- --ignored --nocapture
```

## Bilinen eksikler

- **Gerçekten açılıp denenen türler:** Vanilla, Fabric, Forge ve NeoForge 26.3, Forge 1.16.5, Paper 1.20.1, NeoForge 1.21.1, bot oyuncularla Vanilla ve Fabric 26.1.2. Forge ve NeoForge kurucusu Windows'ta çalıştırılmadı.
- Kurucuların indirdiği kütüphaneleri kurucu kendisi doğrular; biz yalnızca kurucuyu doğrularız.
- İzin listesi gerçek Paper 26.3'te denendi. Zararlar ve geri alma denenmedi. CoreProtect'in kayıt düzeni ve iletileri 25.0 jar'ından okundu, testler yapay veritabanı kullanır.
- Nether ve End'de geri alma komutuna `r:#<dünya>` eklenir; gerçek sunucuda doğrulanmadı.
- **Gerçek Paper'da denenen:** 26.3 ile kurulum, başlatma, konsol, TPS ve durdurma; 26.1.2 ile bot oyuncuların girişi, konumu, canı, kipi, envanteri ve sohbeti. Gerçek oyun istemcisiyle ve 26.3'te oyuncuyla denenmedi. `gercek_paper` testinin kendisi henüz koşturulmadı.
- **Windows'ta çalıştırılmadı,** yalnızca derlemesi ve clippy'si denetlendi. Windows'ta arkada açık kalan süreç dünya kaydedilmeden kapatılır.
- Sorduğumuz komutlar arayüzün konsolunda görünmez ama Paper'ın kendi `logs/latest.log` dosyasına yazılır.
- Adı `[A-Za-z0-9_]{1,16}` dışında olan oyuncular (örneğin Geyser'ın `.Ad` biçimi) listeye girmez.
- Eklentilerin açtığı ek dünyalarda konum `None` kalır. Sohbet biçimini değiştiren eklentilerde sohbet satırı `Info` görünür.
- Konsol geçmişi bellektedir (son 2000 satır), servis kapanınca silinir.
- Silmeden önce yedek alınmaz; önceki yedekler durur.
- Yedek ve geri dönüş gerçek Paper 26.3'te denendi; oyuncu bağlıyken, servis çökerken ve Windows'ta denenmedi.
- Eklentiler canlı Modrinth'ten kurulup güncellendi ama gerçek Paper'a yükletilmedi. Kilitli dosya yalnızca taklit edildi.
- Açık sunucuda silinen eklenti listeden hemen düşer ama yeniden başlatana kadar çalışır; sözleşmede bunu gösterecek alan yok.
- Kapalı duran zorunlu eklenti kurulu sayılır, kendiliğinden açılmaz.
- Harita önbelleğinin boyut sınırı yoktur; karo başına yaklaşık yarım MB'a kadar çıkabilir. Silmek zararsızdır.
- Harita, çalışan Paper 26.1.2 sunucusunda servis üzerinden denendi; büyük dünyada denenmedi.
- macOS'ta Java indirilmez.
