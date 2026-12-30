// Ölçü: "slice.olcu" odunun yığın boyunu ve 100 birimlik toplamaların sonucunu yazar.
using Oxide.Core;

namespace Oxide.Plugins
{
    [Info("Slice Olcu", "SliceGame", "1.0.0")]
    [Description("Çarpanları ölçer")]
    public class SliceOlcu : RustPlugin
    {
        [ConsoleCommand("slice.olcu")]
        private void Measure(ConsoleSystem.Arg arg)
        {
            arg.ReplyWith("yigin " + Stack("wood") + " su " + Stack("water")
                + " toplama " + Gather("wood") + " kafatasi " + Gather("skull.wolf") + ".");
        }

        private static int Stack(string name) => ItemManager.FindItemDefinition(name).stackable;

        private static int Gather(string name)
        {
            var item = ItemManager.CreateByName(name, 100);
            Interface.CallHook("OnDispenserGather", new object[] { null, null, item });
            var amount = item.amount;
            item.Remove();
            return amount;
        }
    }
}
