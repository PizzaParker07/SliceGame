// Yalnız elle denemek için: oyuncusuz sunucuya oyuncu gövdesi koyar. Pakete girmez.
// Oyun klasöründe slice-govde.txt ortaya çıkarsa içindeki SteamID ile; "yuru" ve "uyu" da anlar.
using System;
using System.IO;
using System.Threading;

namespace SliceGame
{
    public class Govde : IHarmonyModHooks
    {
        private static Timer timer;

        public void OnLoaded(OnHarmonyModLoadedArgs args)
        {
            // Oyunun klasörü; ortam değişkeni Wine'da süzülüyor.
            string file = Path.Combine((string)System.Type.GetType("UnityEngine.Application, UnityEngine.CoreModule")
                .GetProperty("dataPath").GetValue(null, null), "../slice-govde.txt");
            SynchronizationContext main = SynchronizationContext.Current;
            timer = new Timer(delegate { main.Post(delegate { Look(file); }, null); }, null, 1000, 1000);
        }

        public void OnUnloaded(OnHarmonyModUnloadedArgs args) { timer.Dispose(); }

        private static void Look(string file)
        {
            if (!File.Exists(file)) return;
            string[] words = File.ReadAllText(file).Trim().Split(' ');
            File.Delete(file);
            string said;
            try { said = Do(words); }
            catch (Exception e) { said = e.ToString(); }
            File.WriteAllText(file + ".yanit", said);
        }

        private static object body;

        private static string Do(string[] words)
        {
            Game.Ready.ToString();
            if (words[0] == "uyu") { Game.Call(body, "StartSleeping"); return "uyudu"; }
            if (words[0] == "yuru")
            {
                object transform = Game.Get(body, "transform");
                object to = Game.Get(transform, "position");
                Type vector = to.GetType();
                vector.GetField("x").SetValue(to, (float)vector.GetField("x").GetValue(to) + 5f);
                Game.Set(transform, "position", to);
                return "yürüdü";
            }
            object server = Game.Static("GameManager", "server");
            System.Reflection.MethodInfo create = null;
            foreach (System.Reflection.MethodInfo one in server.GetType().GetMethods())
                if (one.Name == "CreateEntity" && one.GetParameters().Length == 4) create = one;
            object at = Activator.CreateInstance(create.GetParameters()[1].ParameterType);
            at.GetType().GetField("y").SetValue(at, 60f);
            object turn = Activator.CreateInstance(create.GetParameters()[2].ParameterType);
            turn.GetType().GetField("w").SetValue(turn, 1f);
            body = create.Invoke(server, new object[] { "assets/prefabs/player/player.prefab", at, turn, true });
            Game.Call(body, "Spawn");
            System.Reflection.FieldInfo id = Game.Class("BasePlayer").GetField("userID");
            id.SetValue(body, ulong.Parse(words[0]));
            Game.Set(body, "UserIDString", words[0]);
            Game.Set(body, "_displayName", "Sahte Oyuncu");
            // Bağlı sayılsın: `playerlist` bağlantısı olmayanda hata veriyor.
            object net = Game.Get(body, "net");
            System.Reflection.MemberInfo[] seat = net.GetType().GetMember("connection");
            Type kind = seat[0] is System.Reflection.PropertyInfo
                ? ((System.Reflection.PropertyInfo)seat[0]).PropertyType : ((System.Reflection.FieldInfo)seat[0]).FieldType;
            object link = Activator.CreateInstance(kind);
            Game.Set(link, "userid", ulong.Parse(words[0]));
            Game.Set(link, "username", "Sahte Oyuncu");
            Game.Set(link, "ipaddress", "127.0.0.1:1");
            Game.Set(net, "connection", link);
            object lookup = Game.Static("BasePlayer", "activePlayerLookup");
            lookup.GetType().GetProperty("Item").SetValue(lookup, body, new object[] { ulong.Parse(words[0]) });
            object list = Game.Static("BasePlayer", "activePlayerList");
            list.GetType().GetMethod("Add").Invoke(list, new object[] { body });
            return "kondu uyuyor=" + Game.Call(body, "IsSleeping") + " olu=" + Game.Call(body, "IsDead") + " can=" + Game.Get(body, "_health");
        }
    }
}
