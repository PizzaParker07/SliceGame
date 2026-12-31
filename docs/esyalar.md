# Eşya verme

Oyuncu sayfasından eşya verilir. Kod: `itemlist.rs` (liste), `itempic.rs` (mod simgeleri), `iconpack.rs` (simge paketi), `items.rs` (siteden gelen simgeler), `give.rs` (verme), `hands.rs` (seçilen yere koyma).

## Minecraft: liste nereden

Bir sürümün listesi ilk istendiğinde `client.jar` Mojang'dan iner (26.3'te 41 MB), içinden model, doku ve adlar `esya-listesi/<sürüm>.zip` olarak saklanır (2,6 MB), gerisi silinir. Türkçe adlar oyunun varlık dizinindendir. Modlar için hiçbir şey inmez, `mods/` içindeki jar'lar okunur. Hazır liste sunucu başına saklanır; sürüm ya da mod dosyaları değişince yenilenir. Hiçbiri repoya ya da pakete girmez.

| Sürüm | Var sayılan eşya |
|---|---|
| 1.21.4 ve sonrası | `assets/<ad>/items/*.json` |
| 1.13 – 1.21.3 | `models/item/*.json` **ve** dil dosyasında adı olan. Vanilla'da iki ek: `*_smithing_template` alınır, `*_wall_fan` alınmaz |
| 1.7 – 1.12.2 | `olditems.txt`: bugünkü kimlik → eski ad ve veri değeri. Adlar 1.13.2'nin dosyalarından |
| 1.2.5 – 1.6.4 | Aynı tablo, sayıyla |

Oyunun kendi kayıt çıktısıyla (`--reports`) karşılaştırıldı: 26.3'te 1657, 1.21.3'te 1374, 1.20.1'de 1254, 1.13.2'de 789 eşya, **eksik ya da fazla yok** (`air` dışında). Yığın boyları 26.3 ve 1.21.3'te birebir. Deneme: `SLICE_MC=<klasör> cargo test -p slice-service --lib the_games_own_register -- --ignored`.

Modlarda:

- Yalnız yüklü modların kendi ad alanı sayılır; başka mod için konmuş uyum dosyası eşya getirmez. İç içe jar'lara (`META-INF/jarjar`, `META-INF/jars`) da bakılır.
- Eski Forge (1.7 – 1.20.1) eşya kimliklerini dünyaya yazar (`level.dat`); varsa liste oradandır. 1.12.2 ve öncesinde mod eşyaları **yalnız** oradan bilinir, yani sunucu en az bir kez açılmış olmalıdır.
- Elenemeyen: modun dosyasını koyup kaydetmediği eşya. Verilirse oyun "Unknown item" der, biz de söyleriz.
- Bilinmeyen: modların yığın boyu (64 yazılır), kayıtlı adı olmayan eşyanın adı (kimliğinden türetilir), 1.12.2 ve öncesinde mod eşyasının veri değerli türleri (yalnız 0).
- 1.9 – 1.12.2'de çağırma yumurtaları listede yoktur: türü veri değeriyle değil etiketle seçilir.

## Simgeler

Arayüz bütün simgeleri tek pakette alır: `/v1/servers/<sunucu>/icons.bin` (biçimi `slice_proto::icons`). Paketi servis hazırlar (`iconpack.rs`), sürüm ve mod kümesi başına `esya-listesi/simge-*.paket` olarak saklar; aynı kümedeki sunucular paylaşır, kullanılmayan silinir. 503: hazırlanıyor, biraz sonra yeniden sor. 404: sunucu kurulu değil. Pakette olmayan eşya için ne yapılacağını `Rest` söyler: `Coming` paket yenilenecek, `None` simgesi yok, `Ask` görünürse tek tek iste (`/v1/servers/<sunucu>/items/<ad>.png`).

- Simgeler oyunun ve modların dosyalarından çizilir: düz eşya dokularından, blok envanterdeki duruşuyla modelinden.
- Biçimi oyunun kodunda olanlar (sandık, yatak, kafa, 1.21.4 öncesinde çağırma yumurtası; 26.3'te onlarca eşya) siteden tamamlanır. Paket önce onlarsız gelir (`Rest::Coming`), tamamlanınca yenilenir. Ağ yoksa sonra yeniden denenir.
- `Rest::None` iken pakette olmayanın simgesi yoktur; adı yazılır. Biomes O' Plenty ve Sophisticated Storage'ın 645 eşyasından 31'i böyledir, biçimleri modun kendi koduna bağlıdır.
- 1.21.4 öncesinde yaprak, çim, deri zırh ve iksirin rengi dosyada yazmaz; oyunun varsayılan rengi elle konur.
- 6000'den çok eşyada simgeler 64 yerine 32 pikseldir. Animasyonun ilk karesi alınır.
- Tek tek istek de durur: `/v1/items/<ad>.png`, mod eşyası kimliğiyle (`biomesoplenty:fir_planks.png`). Paket ilk kez hazırlanırken görünen eşyalar böyle gelir.

Ölçüm (NeoForge 26.3 + iki mod, 2302 eşya, Linux, 4 çekirdek):

| | Eskiden | Şimdi |
|---|---|---|
| İlk kez | Oyununkiler siteden tek tek, biri ~190 ms: 208'i 12,8 sn, hepsi ~100 sn. Modlar 7,3 sn | 0,9 sn (oyun dosyası indikten sonra); siteden gelenler 1,5 sn'de tamam |
| Sonra | Eşya başına ayrı bağlantı (~6 ms, üç işçi): hepsi yaklaşık 6 sn | Paket 0,08 sn, hepsi çizime hazır 0,2 sn |

Eskiden simgeler haritanın karoları ve 3B parçalarıyla aynı üç işçiyi bekliyordu; artık kendi kuyrukları var. Arayüzde `Art::icon(&key)` üç hâl döner: `Icon::Ready(resim)`, `Waiting` (yeri boş çizilir), `Missing` (adı yazılır). Resim ilk görüldüğünde yapılır.

## Verme

- Oyuncu oyunda ve sunucu açık olmalı. Oyuncu adı, kimlik ve adet denetlenir; komuta başka bir şey yazılamaz.
- `give <oyuncu> <kimlik> <adet>`; Paper'da `minecraft:give`, çünkü eklentiler `/give`'i değiştirebiliyor. 1.12.2 ve öncesinde tek komut en çok 64 verir, fazlası parça parça yazılır. Yarıda kalırsa kaç tane verildiği söylenir ve geçmişe o yazılır.
- Sonuç yanıt satırından bilinir. Oyun çok fazlasını reddederse (yeni sürümlerde 100 yığın) sınır söylenir.
- **Envanter dolu:** eşya oyuncunun ayağına düşer, oyunun yanıtı aynıdır; ayırt edilemez.
- Geçmişe `Give` olarak, notu "64 minecraft:oak_log" biçiminde yazılır. Oyundan `/give` ile verilen de yazılır, ama oyun kimliği söylemediği için adıyla: "64 Oak Log".

## Seçilen yere koyma ve taşıma

Kod: `hands.rs`; `Ask::PutItem`, `Ask::MoveItem`. Yer numaraları `Reply::Inventory`'dekilerle aynıdır:

| Numara | Komuttaki adı | Oyunun kaydındaki yeri |
|---|---|---|
| 0 – 8 | `hotbar.0` – `hotbar.8` | `Inventory`, `Slot` aynı |
| 9 – 35 | `inventory.0` – `inventory.26` | `Inventory`, `Slot` aynı |
| 100, 101, 102, 103 | `armor.feet`, `.legs`, `.chest`, `.head` | 1.21.4'e kadar `Inventory`'de aynı `Slot`; 1.21.5'ten beri `equipment.feet` ... |
| -106 | `weapon.offhand` | 1.21.4'e kadar `Inventory`'de -106; 1.21.5'ten beri `equipment.offhand` |

Adlar ve aralıklar 26.3'ün kodundan okundu (`SlotRanges`).

**Sürümler:** 1.17+ `item replace`, 1.13 – 1.16 `replaceitem`. 1.12.2 ve öncesinde açık hata döner: `replaceitem` 1.8'de var, ama o sürümler envanteri söylemez. Orada ne olduğu bilinmeden üstüne yazmak eşya kaybettirir.

Taşıma, oyunun içindeki canlı bağlantı (`agent.rs`) kuruluysa önce onunla yapılır: iki yer tek seferde değişir, boş yer gerekmez. Aşağıdakiler bağlantı yokken ve koyarken geçerlidir.

**Kayıp olmaması:**

- Yer, işlemden hemen önce taze okunur; `was` tutmuyorsa dokunulmaz.
- Her adım tek komuttur: `execute as <oyuncu> if entity @s[nbt=...] run ...`. Oyun koşula ve değişikliğe aynı anda bakar. Üstüne yazılacak eşyanın bir kopyasının başka yerde durduğu da koşuldadır.
- Koşula eşyanın oyunun yazdığı bütün özellikleri konur. Oyunun karşılaştırması kısmidir ("hasarlı kılıç", hasarlı ve büyülüye de uyar); iki eşya karışabiliyorsa öteki olmadığı da sorulur.
- Dolu iki yer, çantadaki boş bir yer üzerinden değiştirilir. Boş yer yoksa hata döner.
- Bir yer eşyayı almazsa eski hâline dönülür. En kötü sonuç fazladan bir kopyadır ve söylenir.
- Oyunun komutlarını taklit eden sınamada, adımların arasına rastgele oyuncu hamleleri konan 20.000 turda kayıp yok.
- Kalan küçük açık: oyuncu tam o anda aynı yere, aynı eşyanın **daha çok** özellikli başka bir tanesini koyarsa koşul onu ayırt edemeyebilir. Adımlar birlikte yazıldığı için olağan durumda aynı tick'te işlenir.

**Zırh yeri** (26.3'ün kodu): baş ve ikinci el her eşyayı alır, yani kafaya toprak konabilir. Göğüs, bacak ve ayak yalnızca kendi zırhını alır; oyun reddeder, biz hata döneriz, hiçbir şey değişmez.

**Yaratıcı kip** (26.3'ün kodu): istemci kendiliğinden yalnız yaratıcı envanter ekranı **açıkken** geri yazar, yazdığı da sunucudan az önce aldığı eşyadır; sonuç aynıdır. Oyuncu o anda kendisi tıklarsa onun koyduğu geçerli olur, çünkü yaratıcı kipte sunucu istemcinin yazdığını kabul eder.

Uzunluğu 60.000 harfi aşan eşya (içi dolu sandık gibi) ve oyunun kısaltarak yazdığı çok uzun listeler taşınmaz, hata döner. Geçmişe yalnız `PutItem` ile konan eşya yazılır.

**Gerçek sunucuda denenmedi.**

## Rust

Liste oyunun `Bundles/items/*.json` dosyalarındandır (2638'de 1328 eşya); Carbon gerekmez. Adlar İngilizcedir, sunucuda Türkçesi yoktur. Kısa adında boşluk olan üç eşya ("legacy bow" gibi) listede yoktur.

**Simgeler** (`rusticons.rs`): sunucunun dosyalarında eşya resmi yoktur (paketlerinde yalnız 71 küçük resim var).

1. Bu bilgisayarda Rust oyunu kuruluysa `steamapps/common/Rust/Bundles/items/<kısa ad>.png` okunur, hiçbir şey inmez. Steam'in olağan yerlerine ve `libraryfolders.vdf`'deki kitaplıklara bakılır. **Gerçek oyunla denenmedi**; klasör düzeni varsayımdır, yalnız sahte klasörle sınandı.
2. Değilse ekranda görünen eşya, bizim [`rustdatabase`](https://github.com/PizzaParker07/rustdatabase) depomuzun yayın adresinden iner (`https://pizzaparker07.github.io/rustdatabase/v1/icons/thumb/<kısa ad>.webp`, 128 piksel), 64 piksele küçültülüp `rust-esyalar/` içinde PNG olarak saklanır.

Depo 2637 sürümünden 1322 eşyanın 1312'sinin resmini taşır; 2638'in 1328 eşyasından 16'sı eksiktir, çoğu gizli parçadır. Eksik eşya resimsiz, adıyla görünür. Adres depoda GitHub Pages açılmadan 404 verir. Uygulamaya anahtar konmaz, depo özelken dosyaları okunamaz.

Resimler Facepunch'ındır; bu repoya ve pakete girmez.

Komut `inventory.giveto <SteamID64> <kısa ad> <adet>`. Gerçek sunucuda, eklentiyle oluşturulan sahte oyuncu gövdesinde denendi: eşya envantere girdi, "Couldn't find player!" ve "Invalid Item!" görüldü. "Couldn't give item (inventory full?)" oyunun kodundan okundu, görülmedi. Yığını aşan adet tek büyük yığın olarak girer (24000 odun → 2000 ve 23500). Koduna göre oyun bunu sohbette duyurur; görülmedi. Gerçek oyuncuyla denenmedi.

## Denenmeyen

Minecraft'ta verme, bot ya da gerçek oyuncuyla **denenmedi**; yanıtlar sürümlerin dil dosyalarından (1.3.2 – 26.3) ve 1.2.5'in kodundan okundu.
