// Bilerek bozuk: 10. satır derlenmez. Hata kutusunu denemek için.
namespace Oxide.Plugins
{
    [Info("Slice Bozuk", "SliceGame", "1.0.0")]
    [Description("Derlenmeyen örnek")]
    public class SliceBozuk : RustPlugin
    {
        private void Init()
        {
            int sayi = "yazi";
        }
    }
}
