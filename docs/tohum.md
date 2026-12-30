# Tohum haritası ve bütün sürümler

30 Aralık 2026 kararı (kullanıcının isteği): sunucuya arazi ÜRETTİRİLMEZ. Makineyi yorar, diski
doldurur. Bunun yerine:

1. **Alt katman, tohumdan:** Gezilmemiş yerler, sunucunun tohumu ve sürümünden bizim tarafımızda
   hesaplanır (biyom, yaklaşık yükseklik, yapılar). Oyun sunucusuna hiç dokunmaz, kapalıyken de çalışır.
2. **Üst katman, gerçek dünya:** Oyuncuların gezdiği chunk'lar dünya dosyasından okunup üstüne biner.
3. Kullanıcı farkı görür: tohum katmanı hafif soluk çizilir.

`forceload` ile üretim, ilk çevre üretimi ve "Haritayı genişlet" kaldırıldı.

## Hesap nasıl yapılır?

| Sürüm | Yol |
|---|---|
| 1.18 ve sonrası | Oyunun kendi kuralları okunur, sürüme özel kod yazılmaz |
| 1.0 – 1.17 | Katmanlı biyom üretimi: cubiomes (MIT) Rust'a taşınır ya da derlenir |

26.4.1'de doğrulandı (sunucu açmadan):

- `server.jar` içindeki `META-INF/versions/<s>/server-<s>.jar`: `data/minecraft/worldgen/`
  altında `noise_settings` (8), `density_function` (63), `noise` (67), `structure_set` (22).
- Biyom kuralları kodda durur, veri üreticisiyle çıkar: `java -DbundlerMainClass=net.minecraft.data.Main
  -jar server.jar --reports --output <klasör>` → `reports/biome_parameters/minecraft/{overworld,nether}.json`
  (7595 kural, 3,5 MB; Java 25 ile 14 sn). Sürüm başına bir kez, sonuç önbellekte.
- Bu dosyalar zaten kullanıcının bilgisayarındadır. Repoya ve pakete girmez.
- Mod ve veri paketi biyomları da aynı biçimdedir; `mods/` ve `world/datapacks/` sonra eklenebilir.

Doğruluk ölçüsü: gerçek dünya dosyalarındaki biyomlarla karşılaştırma (hedef %99+, 4 blokluk hücrede).

## Adresler

- `/v1/servers/{server}/worlds/{world}/seed/{zoom}/{x}/{z}.png`: `tiles` ile aynı zoom ve boyut, saydam
  yeri olmaz. Hazır değilse 404; hazır olunca `Event::Tiles` değil `MapInfo.seeded` (arayüz `Ask::Map` sorar).
- `Ask::Places { area }`: `guess: true` olanlar hesaplanmıştır.

## Eski sürümler

Kaynaklarda gerçekten olanlar (30 Aralık 2026): Vanilla sunucusu 1.2.5'ten başlar (öncesinde Mojang
sunucu dosyası vermiyor), Paper 1.7.10 ve 1.8.8'den, Forge 1.1'den (kurucusu çalışanlar), Fabric 1.14'ten,
NeoForge 1.20.1'den. Liste kaynaktan gelir; açılamayacağı bilinen sürüm gösterilmez.
1.12.2 ve öncesi chunk'lar sayısal blok kimliği kullanır (`Blocks`, `Data`, `Add`).

## Doğruluk verisi

`crates/slice-seed/tests/veri/<sürüm>.csv`: gerçek sunucuların ürettiği dünyalardan örneklenmiş
hücreler (4 blokluk x, y, z ve biyom adı; 1.16.5'te sayısal kimlik). İlk satırda tohum. 1.21.1 NeoForge,
1.20.1 Paper, 26.3 Paper, 26.4.1 ve 26.1.2 Vanilla, 1.16.5 Forge dünyasıdır.

1.12.2, 1.7.10 ve 1.2.5 dosyaları Vanilla dünyalarındandır ve biçimi farklıdır: blok x, z ve sayısal biyom.
