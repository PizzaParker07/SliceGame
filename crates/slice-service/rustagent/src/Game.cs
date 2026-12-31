// Oyunun sınıflarına adlarıyla ulaşır. Aylık güncellemede biri değişirse eksikler söylenir, yalnız o
// özellik kapanır; derlenmiş bağ olmadığı için yükleme hatası olmaz.
using System;
using System.Collections;
using System.Collections.Generic;
using System.Reflection;

namespace SliceGame
{
    internal static class Game
    {
        private const BindingFlags Any = BindingFlags.Public | BindingFlags.NonPublic
            | BindingFlags.Instance | BindingFlags.Static | BindingFlags.DeclaredOnly;
        private static readonly Dictionary<string, MemberInfo> Known = new Dictionary<string, MemberInfo>();
        private static Assembly code;

        internal static bool Ready
        {
            get
            {
                if (code == null)
                {
                    foreach (Assembly one in AppDomain.CurrentDomain.GetAssemblies())
                        if (one.GetName().Name == "Assembly-CSharp") code = one;
                }
                return code != null;
            }
        }

        internal static Type Class(string name)
        {
            Type type = code.GetType(name);
            if (type == null) throw new MissingMemberException(name);
            return type;
        }

        private static MemberInfo Find(Type type, string name, int arguments)
        {
            string key = type.FullName + "." + name + "/" + arguments;
            MemberInfo found;
            if (Known.TryGetValue(key, out found)) return found;
            for (Type at = type; at != null && found == null; at = at.BaseType)
            {
                foreach (MemberInfo one in at.GetMember(name, Any))
                {
                    MethodInfo method = one as MethodInfo;
                    if (method == null ? arguments < 0 : Takes(method, arguments))
                    {
                        found = one;
                        break;
                    }
                }
            }
            if (found == null) throw new MissingMemberException(type.Name + "." + name);
            Known[key] = found;
            return found;
        }

        // Güncelleme sona seçmeli değer ekleyebilir; onlar varsayılanıyla doldurulur.
        private static bool Takes(MethodInfo method, int given)
        {
            ParameterInfo[] wants = method.GetParameters();
            return given >= 0 && wants.Length >= given && (wants.Length == given || wants[given].IsOptional);
        }

        private static object[] Fill(MethodInfo method, object[] given)
        {
            ParameterInfo[] wants = method.GetParameters();
            object[] all = new object[wants.Length];
            for (int i = 0; i < all.Length; i++) all[i] = i < given.Length ? given[i] : wants[i].DefaultValue;
            return all;
        }

        internal static object Get(object of, string name) { return Read(Find(of.GetType(), name, -1), of); }

        internal static object Static(string type, string name) { return Read(Find(Class(type), name, -1), null); }

        private static object Read(MemberInfo member, object of)
        {
            FieldInfo field = member as FieldInfo;
            return field != null ? field.GetValue(of) : ((PropertyInfo)member).GetValue(of, null);
        }

        internal static void Set(object of, string name, object value)
        {
            MemberInfo member = Find(of.GetType(), name, -1);
            FieldInfo field = member as FieldInfo;
            if (field != null) field.SetValue(of, value);
            else ((PropertyInfo)member).SetValue(of, value, null);
        }

        internal static object Call(object of, string name, params object[] with)
        {
            MethodInfo method = (MethodInfo)Find(of.GetType(), name, with.Length);
            return method.Invoke(of, Fill(method, with));
        }

        internal static object CallStatic(string type, string name, Type first, params object[] with)
        {
            foreach (MemberInfo one in Class(type).GetMember(name, Any))
            {
                MethodInfo method = one as MethodInfo;
                if (method == null || !Takes(method, with.Length)) continue;
                if (first != null && method.GetParameters()[0].ParameterType != first) continue;
                return method.Invoke(null, Fill(method, with));
            }
            throw new MissingMemberException(type + "." + name);
        }

        internal static float Float(object value) { return Convert.ToSingle(value); }

        internal static IEnumerable Each(object list) { return (IEnumerable)list; }

        // Unity'nin silinmiş nesnesi null değildir ama öyle sayılır.
        internal static bool Gone(object thing) { return thing == null || thing.Equals(null); }
    }
}
