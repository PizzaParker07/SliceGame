// Oyunun Rust.Harmony.dll'indeki arayüzün yalnız imzası; derlerken onun yerine geçer, pakete girmez.
// Oyunun dosyası repoya konmasın diye elle yazıldı.
public class OnHarmonyModLoadedArgs { }
public class OnHarmonyModUnloadedArgs { }
public interface IHarmonyModHooks
{
    void OnLoaded(OnHarmonyModLoadedArgs args);
    void OnUnloaded(OnHarmonyModUnloadedArgs args);
}
