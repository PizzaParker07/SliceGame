# Windows paketi

`shaders/`, `gpui_renderer_d3d11` 0.3.0 içindeki `src/shaders.hlsl` dosyasından (Apache-2.0) Microsoft `fxc` ile derlendi. GPUI sürümü değişince yeniden derlenmelidir:

```
fxc /nologo /T vs_4_1 /E quad_vertex /Fo quad_vs.cso /O3 shaders.hlsl
```

Modüller: quad, opaque_quad, shadow, path_tile, underline, monochrome_sprite, subpixel_sprite, polychrome_sprite. Her biri için `_vertex` → `vs_4_1` ve `_fragment` → `ps_4_1`.

`fxc.exe` ve `d3dcompiler_47.dll`, NuGet'teki `Microsoft.Windows.SDK.CPP` paketinin `c/bin/<sürüm>/x64` klasöründedir; Linux'ta Wine ile çalışır.

Paket göndermeden önce `slicegame.exe` en az bir kez açılmalıdır (Windows ya da Wine): eksik çizim kodu derlemede hata vermez, pencere açılırken verir.

16 dosya, Actions'taki Windows makinesinin 0.1.2 için kendi `fxc`'siyle derledikleriyle bayt bayt aynıdır. Özetleri `tools/paket/win-linux/cizim-kodlari.txt` içindedir; kodlar yenilenince o da yenilenir.
