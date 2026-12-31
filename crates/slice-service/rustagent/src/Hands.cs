// Oyuncunun eşyalarını ve canını değiştirir. Yanıt "done" ya da nedenin adıdır; servis Türkçesini yazar.
// Kural: başarısız işlemden sonra her eşya eski yerindedir.
using System;
using System.Globalization;

namespace SliceGame
{
    internal static class Hands
    {
        internal static string Name(object item) { return (string)Game.Get(Game.Get(item, "info"), "shortname"); }

        private static int Amount(object item) { return (int)Game.Get(item, "amount"); }

        internal static string Do(string[] line)
        {
            object player = null;
            foreach (object one in Game.Each(Game.Static("BasePlayer", "activePlayerList")))
                if (!Game.Gone(one) && (string)Game.Get(one, "UserIDString") == line[2]) player = one;
            if (player == null) return "gone";
            if ((bool)Game.Call(player, "IsDead")) return "dead";
            if ((bool)Game.Call(player, "IsSleeping")) return "asleep";
            switch (line[0])
            {
                case "M": return Move(player, int.Parse(line[3]), int.Parse(line[4]));
                case "I": return Put(player, int.Parse(line[3]), line[4], Count(line[5]), line[6], Count(line[7]));
                case "V": return Vitals(player, line[3], line[4], line[5]);
                default: return "error\t" + line[0];
            }
        }

        private static int Count(string text) { return text == "" ? 0 : int.Parse(text); }

        // 0-5 kemer, 10-33 çanta, 100-107 giyilenler.
        private static object Container(object inventory, ref int slot)
        {
            string name = slot >= 100 ? "containerWear" : slot >= 10 ? "containerMain" : "containerBelt";
            slot -= slot >= 100 ? 100 : slot >= 10 ? 10 : 0;
            object container = Game.Get(inventory, name);
            return container != null && slot < (int)Game.Get(container, "capacity") ? container : null;
        }

        private static bool Is(object container, object inventory, string name)
        {
            return ReferenceEquals(container, Game.Get(inventory, name));
        }

        private static string Move(object player, int from, int to)
        {
            object inventory = Game.Get(player, "inventory");
            object source = Container(inventory, ref from), target = Container(inventory, ref to);
            if (source == null || target == null) return "slot";
            object item = Game.Call(source, "GetSlot", from);
            if (item == null) return "empty";
            if (ReferenceEquals(source, target) && from == to) return "done";
            object other = Game.Call(target, "GetSlot", to);
            if (Locked(source) || Locked(target) || Locked(item) || other != null && Locked(other)) return "locked";
            // Oyun, uymayan öteki giysiyi kendiliğinden çantaya ya da yere atardı.
            if (Is(target, inventory, "containerWear") && Clash(target, item, other)) return "clash";
            if (other != null && Is(source, inventory, "containerWear") && Clash(source, other, item)) return "clash";
            LetGo(player, item);
            if (other != null) LetGo(player, other);
            Game.Call(item, "MoveToContainer", target, to, false, false, null, true);
            Finish(inventory);
            // Oyun takası geri aldığında da `true` döner; yerine bakılır.
            return At(item, target, to) && (other == null || At(other, source, from)) ? "done" : "refused";
        }

        private static string Put(object player, int slot, string name, int count, string was, int wasCount)
        {
            object inventory = Game.Get(player, "inventory");
            object target = Container(inventory, ref slot);
            if (target == null) return "slot";
            object old = Game.Call(target, "GetSlot", slot);
            if ((old == null ? "" : Name(old)) != was || old != null && Amount(old) != wasCount) return "changed";
            if (Locked(target) || old != null && Locked(old)) return "locked";
            // İçindekiler arayüzde görünmüyor, haber vermeden yok edilmez.
            if (old != null && (bool)Game.Call(old, "IsBackpack") && (int)Game.Call(old, "GetChildItemCount") > 0) return "full";
            object fresh = null;
            if (name != "")
            {
                object kind = Game.CallStatic("ItemManager", "FindItemDefinition", typeof(string), name);
                if (Game.Gone(kind)) return "unknown";
                fresh = Game.CallStatic("ItemManager", "Create", kind.GetType(), kind, count);
                if (fresh == null) return "unknown";
                int most = (int)Game.Call(fresh, "MaxStackable");
                string no = count > most ? "many\t" + most.ToString(CultureInfo.InvariantCulture)
                    : Is(target, inventory, "containerWear") && Clash(target, fresh, old) ? "clash" : null;
                if (no != null)
                {
                    Drop(fresh);
                    return no;
                }
                Game.Call(fresh, "OnVirginSpawn");
            }
            if (old != null)
            {
                LetGo(player, old);
                Game.Call(old, "RemoveFromContainer", new object[] { null });
            }
            if (fresh != null)
            {
                Game.Call(fresh, "MoveToContainer", target, slot, false, false, null, false);
                if (!At(fresh, target, slot))
                {
                    Drop(fresh);
                    if (old != null) Game.Call(old, "MoveToContainer", target, slot, false, true, null, false);
                    Finish(inventory);
                    return "refused";
                }
            }
            if (old != null) Drop(old);
            Finish(inventory);
            return "done";
        }

        private static string Vitals(object player, string health, string food, string water)
        {
            object body = Game.Get(player, "metabolism");
            if (health != "-")
            {
                float most = Game.Float(Game.Call(player, "MaxHealth"));
                Game.Call(player, "SetHealth", Math.Min(Number(health), most));
            }
            if (food != "-") Game.Call(Game.Get(body, "calories"), "Set", Number(food));
            if (water != "-") Game.Call(Game.Get(body, "hydration"), "Set", Number(water));
            // Oyuncunun ekranına bir sonraki turda gider.
            Game.Set(body, "isDirty", true);
            return "done";
        }

        private static float Number(string text) { return float.Parse(text, CultureInfo.InvariantCulture); }

        private static bool Locked(object thing) { return (bool)Game.Call(thing, "IsLocked"); }

        private static bool At(object item, object container, int slot)
        {
            return ReferenceEquals(Game.Get(item, "parent"), container) && (int)Game.Get(item, "position") == slot;
        }

        // `except` yerinden kalkacak olandır.
        private static bool Clash(object wear, object item, object except)
        {
            object mine = Wearable(item);
            if (mine == null) return false;
            foreach (object one in Game.Each(Game.Get(wear, "itemList")))
            {
                if (one == null || ReferenceEquals(one, item) || ReferenceEquals(one, except)) continue;
                object theirs = Wearable(one);
                if (theirs != null && !(bool)Game.Call(mine, "CanExistWith", theirs)) return true;
            }
            return false;
        }

        private static object Wearable(object item)
        {
            object found = Game.Get(Game.Get(item, "info"), "ItemModWearable");
            return Game.Gone(found) ? null : found;
        }

        // Elindeki eşya yerinden oynayacaksa oyun da önce elinden bıraktırır.
        private static void LetGo(object player, object item)
        {
            if (!ReferenceEquals(Game.Call(player, "GetActiveItem"), item)) return;
            Game.Call(player, "UpdateActiveItem", Activator.CreateInstance(Game.Get(item, "uid").GetType()));
        }

        private static void Drop(object item) { Game.Call(item, "Remove", 0f); }

        private static void Finish(object inventory)
        {
            Game.CallStatic("ItemManager", "DoRemoves", null);
            Game.Call(inventory, "ServerUpdate", 0f);
        }
    }
}
