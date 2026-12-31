// Saniyede on kez, oyunun ana iş parçacığında: istekleri yapar, değişenleri söyler.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Text;

namespace SliceGame
{
    internal static class Hook
    {
        private static readonly CultureInfo Plain = CultureInfo.InvariantCulture;
        private static readonly Dictionary<string, string> Places = new Dictionary<string, string>();
        private static readonly Dictionary<string, string> Vitals = new Dictionary<string, string>();
        // Durduğu yer bir kez daha söylenir: izleyen, yürüyüşü boşuna sürdürmesin.
        private static readonly HashSet<string> Walking = new HashSet<string>();
        private static bool told, watched;
        private static string picked = "", bag;
        private static int turn;

        internal static void Tick()
        {
            if (!Game.Ready) return;
            if (!told)
            {
                // Oyun daha kurulmadıysa liste boştur; sınıflar yerinde mi diye bakılır.
                Game.Static("BasePlayer", "activePlayerList");
                told = true;
                Wire.Send("H\ttick\ttrue");
            }
            string line;
            while (Wire.In.TryDequeue(out line)) Order(line.Split('\t'));
            if (!watched && picked == "") return;
            bool slow = turn++ % 5 == 0;
            bool moved = false;
            HashSet<string> here = new HashSet<string>();
            foreach (object player in Game.Each(Game.Static("BasePlayer", "activePlayerList")))
            {
                if (Game.Gone(player)) continue;
                string id = (string)Game.Get(player, "UserIDString");
                here.Add(id);
                if (watched)
                {
                    string place = Place(player);
                    if (Changed(Places, "P", id, place)) { Walking.Add(id); moved = true; }
                    else if (Walking.Remove(id)) { Wire.Send("P\t" + id + "\t" + place); moved = true; }
                    if (slow) Changed(Vitals, "V", id, Vital(player));
                }
                if (id == picked)
                {
                    string now = Bag(player);
                    if (now != bag) Wire.Send("E\t" + id + "\t" + now);
                    bag = now;
                }
            }
            if (moved) Wire.Send("G");
            Forget(Places, here);
            Forget(Vitals, here);
        }

        private static bool Changed(Dictionary<string, string> known, string kind, string id, string now)
        {
            string before;
            if (known.TryGetValue(id, out before) && before == now) return false;
            known[id] = now;
            Wire.Send(kind + "\t" + id + "\t" + now);
            return true;
        }

        private static void Forget(Dictionary<string, string> known, HashSet<string> here)
        {
            if (known.Count <= here.Count) return;
            foreach (string id in new List<string>(known.Keys))
                if (!here.Contains(id)) known.Remove(id);
        }

        private static string Place(object player)
        {
            object at = Game.Get(Game.Get(player, "transform"), "position");
            object look = Game.Get(player, "viewAngles");
            return string.Format(Plain, "{0:0.00}\t{1:0.00}\t{2:0.00}\t{3:0}",
                Game.Get(at, "x"), Game.Get(at, "y"), Game.Get(at, "z"), Game.Get(look, "y"));
        }

        private static string Vital(object player)
        {
            object body = Game.Get(player, "metabolism");
            return string.Format(Plain, "{0:0.0}\t{1:0}\t{2:0}", Game.Get(player, "_health"),
                Game.Get(Game.Get(body, "calories"), "value"), Game.Get(Game.Get(body, "hydration"), "value"));
        }

        private static string Bag(object player)
        {
            StringBuilder text = new StringBuilder();
            object inventory = Game.Get(player, "inventory");
            Add(text, Game.Get(inventory, "containerBelt"), 0);
            Add(text, Game.Get(inventory, "containerMain"), 10);
            Add(text, Game.Get(inventory, "containerWear"), 100);
            return text.ToString();
        }

        private static void Add(StringBuilder text, object container, int from)
        {
            if (container == null) return;
            foreach (object item in Game.Each(Game.Get(container, "itemList")))
            {
                if (item == null) continue;
                text.Append((from + (int)Game.Get(item, "position")).ToString(Plain)).Append(' ')
                    .Append(Hands.Name(item)).Append(' ')
                    .Append(((int)Game.Get(item, "amount")).ToString(Plain)).Append(';');
            }
        }

        private static void Order(string[] line)
        {
            switch (line[0])
            {
                case "W":
                    watched = line[1] == "1";
                    Places.Clear();
                    Walking.Clear();
                    Vitals.Clear();
                    return;
                case "S":
                    picked = line[1];
                    bag = null;
                    return;
            }
            string answer;
            try { answer = Hands.Do(line); }
            catch (Exception e)
            {
                Exception inner = e.InnerException ?? e;
                answer = "error\t" + Wire.Clean(inner.GetType().Name + ": " + inner.Message);
            }
            Wire.Send("R\t" + line[1] + "\t" + answer);
        }
    }
}
