// Deneme eklentisi: /selam yazana ayardaki sözü söyler. Oyunu değiştirmez.
namespace Oxide.Plugins
{
    [Info("Slice Deneme", "SliceGame", "1.0.0")]
    [Description("/selam yazana selam verir")]
    public class SliceDeneme : RustPlugin
    {
        private class Settings
        {
            public string Selam = "merhaba";
            public bool Acik = true;
            public int Tekrar = 1;
        }

        private Settings settings;

        protected override void LoadDefaultConfig() => Config.WriteObject(new Settings(), true);

        private void Init()
        {
            settings = Config.ReadObject<Settings>();
            Puts("SLICE " + settings.Selam);
        }

        [ChatCommand("selam")]
        private void Hello(BasePlayer player, string command, string[] args)
        {
            for (var i = 0; settings.Acik && i < settings.Tekrar; i++) SendReply(player, settings.Selam);
        }
    }
}
