# Keşif haritası: gerçek dokular, 2B ve 3B

Örnek: wkd.gg/minecraft/world-explorer. Uzaktan 2B harita, yaklaşınca aynı yerin 3B hâli.
Bizim farkımız: tahmin değil, sunucunun gerçek dünyası (oyuncuların yaptıkları ve modlar dahil).

## Yeni sunucuda harita neden boştu?

Minecraft 26.x, kimse girmeden dünyada yalnızca 1 chunk'ı tamamlıyor (gerçek sunucuda sayıldı:
529 kayıtlı chunk'ın 1'i `full`). Bu yüzden:

- Sunucuya arazi ürettirilmez (kullanıcının kararı: makineyi yorar, gereksizdir).
- Harita tohumdan hesaplanır, oyuncuların gezdiği yer dünya dosyasından üstüne çizilir. 3B de
  aynıdır. Ayrıntısı ve doğruluk ölçümü `docs/tohum.md`'de.
- Yapılar dünya dosyasındaki `structures` kayıtlarından okunur; yarım chunk'larda da vardır.

## Dokular

- Mojang'ındır. Repoda, pakette ve belgelerdeki resimlerde bulunmaz.
- Kullanıcı "Özgün dokuları indir" deyince servis, sunucunun sürümüne ait `client.jar`'ı Mojang'ın
  kendi adresinden (piston-meta) indirir, SHA-1'ini doğrular, yalnızca gereken blok doku ve
  modellerini bu bilgisayardaki önbelleğe çıkarır. Jar saklanmaz, hiçbir yere yüklenmez.
- Dokular yokken harita bugünkü kendi renklerimizle çizilir; her şey çalışmaya devam eder.
- Arayüzde görünür: "Mojang ile bağlantısı yoktur. Dokular Mojang'a aittir."
- Modların blokları için doku, `mods/` içindeki jar'lardan okunabilir (sonra).

## İş bölümü

| İş | Nerede |
|---|---|
| Üretim, tohum, doku indirme, yeni adresler | `slice-service` |
| Atlas, dokulu 2B karo, 3B parça örme, yapıları okuma | `slice-mcmap` |
| 3B çizim (wgpu, pencere dışında) | `slice-3d` (yeni) |
| Ekranlar, geçiş, hareket, ses | `slice-app` |

Sözleşme: `slice-proto` (PROTOCOL 4) ve `slice_proto::solid`.

## Oyuncuların görünümü

- `GET /v1/skins/{ad}.png`: 64×64 görünüm, `/v1/faces` ile aynı anahtar ve kurallar. Kollar inceyse `x-slim: 1` başlığı. Yüz ve görünüm aynı indirmeden çıkar, Mojang'a yeni bir istek türü gitmez. 64×32'lik eski görünüm yeni düzene açılır.
- Hesabı olmayan ya da Mojang'a ulaşılamayan oyuncu 404 alır; 3B'de bizim çizdiğimiz sade kıyafetle görünür. Oyunun hazır görünümleri (Steve, Alex) hiçbir yerde kullanılmaz.
- Rust oyuncusu 3B'de insan gövdesiyle görünür (`slice-3d/src/human.rs`): kodla örülür, gölgelendiricide boyanır, oyunun modeli ya da dokusu kullanılmaz. Diz ve dirsek yürüyüşe göre bükülür. Üstündekiler giyilen eşyalardan gelir (`wear.rs`): kazak, pantolon, bot, eldiven, maske, başlık, göğüs zırhı, kilt, sırt çantası, tulum. Renkler yaklaşıktır, kaplamalar (skin) ve elindeki eşya gösterilmez. Giydiği henüz okunmayan sade kıyafetle görünür.
- 3B'de oyuncuya tıklayınca kamera yanına süzülür.

## 3B

- Parça 32×32 blok. Görünmeyen yüzler örülmez, aynı yüzler birleşebilir.
- GPUI 0.3.0 dışarıdan ekran kartı dokusu almıyor. `slice-3d` kendi wgpu aygıtında çizer, kareyi
  belleğe kopyalar, arayüz resim olarak basar. Kare yalnızca bir şey değişince çizilir.
- Hedef: 1440×900'de orta bir ekran kartında 60 kare, 12 parça yarıçap; açılışta 1 sn içinde ilk görüntü.
- Yumuşak güneş gölgesi, köşe gölgesi, su, sis, gündüz ve gece.
