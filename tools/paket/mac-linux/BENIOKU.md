# Mac paketini Linux'ta yapmak (taslak)

GitHub'ın Mac makinesi olmadan Apple Silicon paketi üretir. 0.2.0 deneme paketi 30 Aralık 2026'da böyle yapıldı. **Mac'te açılıp açılmadığı burada henüz bilinmiyor.** Betikler denemedeki hâlleriyle duruyor, yolları geçici klasöre göredir.

- **Apple'ın SDK'sı kullanılmaz.** Bağlamak için gereken adlar `tanimlar/` altında: kütüphanenin yeri ve programımızın çağırdığı simgeler. `tanim.py` bunları Mac'te derlenmiş 0.1.2 programından çıkardı. `libSystem.tbd` Zig'den gelir.
- C kodu Zig 0.13 ile, bağlama `ld64.lld` ile (`zcc`, `zar`, `env.sh`, `yap.sh`).
- Ekran kartı kodları Xcode ister. Bu yüzden `gpui_platform/runtime_shaders` açılır, kodlar uygulama açılırken Mac'te derlenir. `gpui_platform_apple`'ın derleme betiği Linux'ta bu işi atladığı için yama gerekir (`gpui_platform_apple.patch`).
- `denetle.py` her sistem çağrısını 0.1.2 ile karşılaştırır: "açılışta aranacak" ve "yeri farklı" boş olmalıdır. Yeni bir çağrı çıkarsa yeri doğrulanıp tanımına eklenir.
- İmza `rcodesign` 0.29 ile (ad-hoc), CI'daki `codesign -s -` ile aynı türdendir.
