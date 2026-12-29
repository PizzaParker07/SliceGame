# Görsel dil

Ölçü iki örnek: koyu bir müzik çalar (tek zemin, tek vurgu rengi, görsel ağırlıklı) ve RustNull'un harita ekranı.

- **Tek zemin.** Paneller kutu değildir. Pencere neredeyse siyah, ortadaki yüzey bir ton açıktır. Ayırmak için ince çizgi kullanılır, çerçeveli kart kullanılmaz.
- **Tek vurgu rengi.** Her sunucunun kendi rengi vardır (`theme.rs`). Bütün tonlar ondan türer; sunucu değişince uygulama da renk değiştirir.
- **Görsel içerikten gelir.** Sunucu görselleri kendi adasının 3D çizimidir, avatarlar oyuncu adından üretilir.
- **Harita kenardan kenaradır.** Araç çubukları yarı saydam, küçük ve köşelerdedir. Renkler mattır.
- **Sayfa düzeni.** Üstte görsel, büyük başlık ve tek dolu düğme; altında ince çizgili liste.
- **Alt çubuk hep durur.** Seçili sunucu, oyunun saati ve kaynaklar.
