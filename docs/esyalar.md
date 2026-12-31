# Eşya verme

Oyuncu sayfasından eşya verilir. Kod: `itemlist.rs` (liste), `itempic.rs` (mod simgeleri), `items.rs` (oyunun kendi simgeleri), `give.rs` (verme).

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

`/v1/items/<ad>.png` değişmedi; mod eşyası kimliğiyle istenir: `/v1/items/biomesoplenty:fir_planks.png`. Düz eşya dokularından, blok envanterdeki duruşuyla modelinden çizilir. Biomes O' Plenty ve Sophisticated Storage'ın 645 eşyasından 614'ü çizildi. Kalan 31'in biçimi modun kendi koduna bağlı (`sophisticatedstorage:barrel` gibi); onlar 404 döner. Animasyonun ilk karesi alınır, cam gibi yarı saydamlarda arkadaki yüz görünmez.

## Verme

- Oyuncu oyunda ve sunucu açık olmalı. Oyuncu adı, kimlik ve adet denetlenir; komuta başka bir şey yazılamaz.
- `give <oyuncu> <kimlik> <adet>`; Paper'da `minecraft:give`, çünkü eklentiler `/give`'i değiştirebiliyor. 1.12.2 ve öncesinde tek komut en çok 64 verir, fazlası parça parça yazılır. Yarıda kalırsa kaç tane verildiği söylenir ve geçmişe o yazılır.
- Sonuç yanıt satırından bilinir. Oyun çok fazlasını reddederse (yeni sürümlerde 100 yığın) sınır söylenir.
- **Envanter dolu:** eşya oyuncunun ayağına düşer, oyunun yanıtı aynıdır; ayırt edilemez.
- Geçmişe `Give` olarak, notu "64 minecraft:oak_log" biçiminde yazılır. Oyundan `/give` ile verilen de yazılır, ama oyun kimliği söylemediği için adıyla: "64 Oak Log".

## Rust

Liste oyunun `Bundles/items/*.json` dosyalarındandır (2638'de 1328 eşya); Carbon gerekmez. Adlar İngilizcedir, sunucuda Türkçesi yoktur. Simge yoktur.

Komut `inventory.giveto <SteamID64> <kısa ad> <adet>`. Gerçek sunucuda, eklentiyle oluşturulan sahte oyuncu gövdesinde denendi: eşya envantere girdi, "Couldn't find player!" ve "Invalid Item!" görüldü. "Couldn't give item (inventory full?)" oyunun kodundan okundu, görülmedi. Yığını aşan adet tek büyük yığın olarak girer (24000 odun → 2000 ve 23500). Koduna göre oyun bunu sohbette duyurur; görülmedi. Gerçek oyuncuyla denenmedi.

## Denenmeyen

Minecraft'ta verme, bot ya da gerçek oyuncuyla **denenmedi**; yanıtlar sürümlerin dil dosyalarından (1.3.2 – 26.3) ve 1.2.5'in kodundan okundu.
