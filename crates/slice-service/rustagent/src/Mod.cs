// SliceGame'in Rust sunucusunun içindeki ucu. Oyunun HarmonyMods klasöründen yüklenir, oyunun hiçbir
// işlevini değiştirmez. Servis açmadıysa (ortamda SLICE_CANLI yoksa) hiçbir şey yapmaz.
using System;
using System.Threading;

namespace SliceGame
{
    public class Mod : IHarmonyModHooks
    {
        private const int Every = 100;
        private static Timer timer;
        private static int busy;

        public void OnLoaded(OnHarmonyModLoadedArgs args)
        {
            try
            {
                string door = Environment.GetEnvironmentVariable("SLICE_CANLI");
                // Unity'nin ana iş parçacığı; oyunun nesnelerine yalnız oradan dokunulur.
                SynchronizationContext main = SynchronizationContext.Current;
                if (string.IsNullOrEmpty(door) || main == null || !Wire.Start(door)) return;
                timer = new Timer(delegate
                {
                    if (Wire.Closed) { Stop(); return; }
                    // Öncekinin sırası gelmediyse oyun meşguldür, üst üste yığma.
                    if (Interlocked.Exchange(ref busy, 1) == 1) return;
                    main.Post(delegate
                    {
                        try { Hook.Tick(); }
                        catch (Exception e) { Fail(e); }
                        finally { Interlocked.Exchange(ref busy, 0); }
                    }, null);
                }, null, Every, Every);
            }
            catch (Exception e) { Fail(e); }
        }

        public void OnUnloaded(OnHarmonyModUnloadedArgs args)
        {
            Stop();
            Wire.Close();
        }

        private static void Fail(Exception e)
        {
            Exception inner = e.InnerException ?? e;
            Wire.Send("X\t" + Wire.Clean(inner.GetType().Name + ": " + inner.Message));
            Stop();
        }

        private static void Stop()
        {
            Timer old = Interlocked.Exchange(ref timer, null);
            if (old != null) old.Dispose();
        }
    }
}
