# Zararlar

"Evi kim yıktı?" ekranı. Kayıtları [CoreProtect](https://modrinth.com/plugin/coreprotect) tutar (Artistic-2.0); servis okur, geri almayı da ona yaptırır.

## Gerçek Paper 26.3 + CoreProtect 25.0 ile görülenler

- Varsayılan veritabanı DuckDB'dir ve açıkken başka süreç okuyamaz. `plugins/CoreProtect/config.yml` içinde `database-type: sqlite` ile `plugins/CoreProtect/database.db` WAL kipinde açılır, dışarıdan salt okunur okunabilir. İlk açılıştan önce yazılmalı; sonradan değiştirmek eski kayıtları taşımaz (`co migrate-db sqlite` taşır).
- `co_block`: `time` (saniye), `user`, `wid`, `x`, `y`, `z`, `type`, `blockdata`, `action`, `rolled_back`. `action`: 0 kırma, 1 koyma, 2 tıklama.
- `co_container`: `type`, `amount`, `action` (0 alma, 1 koyma), `rolled_back`.
- Adlar `co_user`, `co_material_map` (`minecraft:oak_planks`), `co_world` (`world`, `world_nether`, `world_the_end`) tablolarında. Oyuncu olmayan nedenler `#tnt`, `#creeper`, `#fire` gibi adlardır.
- Kayıtlar birkaç saniye gecikmeyle yazılır.
- Geri alma: `co rollback u:Yaman t:15m c:43,141,-27 r:10`. Bozma: aynı değerlerle `co restore`. Yalnız eşyalar: sona `a:container`.
- `u:` içinde veritabanında hiç geçmeyen bir ad varsa komut bütünüyle reddedilir: `User "#tnt" not found.`
- Biterken `Rollback completed for "yaman".` ve `Modified 21 items, 24 blocks, 1 chunk.` yazar.

- Nether'da `r:#world_nether` eklenince `c:` ve `r:3x1x3` sınırı korunur; 200 blok ötedeki yapıya dokunulmadı.
- `save-all` sonrası "Saved the game" yazısı bölge dosyaları tam yazılmadan gelir. Resim, dosyalar durulunca çizilir.
- Yalnızca `database-type: sqlite` yazan `config.yml` ile ilk açılışta SQLite seçilir, kalan ayarlar tamamlanır.
- Arayüzden denendi: geri alma, yalnız eşyalar, bozma. Denenmedi: patlayan TNT, büyük sunucu, Windows.

## Kurallar

- Zarar, bir oyuncunun koyduğu bloğu başkasının kırması ya da onun sandığından almasıdır. Kendi evini yıkan ve doğal arazi olay sayılmaz.
- Suçlama kayda dayanır. Patlatanı bilinmeyen TNT bir oyuncuya yazılmaz.
- Geri alma yalnız olayın kişileri, zamanı ve yeriyle sınırlıdır.
- Kayıt, eklenti kurulduktan sonra başlar; ekran bunu söyler.

## Eşya simgeleri

[Minecraft Item Gallery](https://mcitemgallery.com/docs) genel adresinden gerektikçe iner ve kullanıcının bilgisayarında saklanır. Resimler Mojang'ındır; repoya ve kurulum paketine konmaz. İnmezse kendi çizimlerimiz görünür.
