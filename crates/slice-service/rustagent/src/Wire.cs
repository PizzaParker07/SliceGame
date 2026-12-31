// Servisle konuşulan hat: satır satır, alanlar sekmeyle ayrılır. Oyunu hiç bekletmez.
using System;
using System.Collections.Concurrent;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;

namespace SliceGame
{
    internal static class Wire
    {
        private static readonly BlockingCollection<string> Out = new BlockingCollection<string>(4096);
        internal static readonly ConcurrentQueue<string> In = new ConcurrentQueue<string>();
        internal static volatile bool Closed;
        private static TcpClient client;

        internal static bool Start(string door)
        {
            string[] lines = File.ReadAllLines(door);
            int port;
            if (lines.Length < 2 || !int.TryParse(lines[0], out port)) return false;
            string secret = lines[1];
            Thread thread = new Thread(delegate() { Run(port, secret); });
            thread.IsBackground = true;
            thread.Name = "SliceGame";
            thread.Start();
            return true;
        }

        // Servis yetişemezse satır atılır; konum ve çanta bir sonraki değişiklikte yine gelir.
        internal static void Send(string line)
        {
            if (!Closed) Out.TryAdd(line);
        }

        internal static string Clean(string text)
        {
            return text.Replace('\t', ' ').Replace('\n', ' ').Replace('\r', ' ');
        }

        internal static void Close()
        {
            Closed = true;
            try { if (client != null) client.Close(); } catch (Exception) { }
        }

        private static void Run(int port, string secret)
        {
            try
            {
                client = new TcpClient(AddressFamily.InterNetwork);
                client.NoDelay = true;
                client.Connect(IPAddress.Loopback, port);
                NetworkStream stream = client.GetStream();
                UTF8Encoding utf8 = new UTF8Encoding(false);
                Thread reader = new Thread(delegate() { Listen(new StreamReader(stream, utf8)); });
                reader.IsBackground = true;
                reader.Name = "SliceGame dinleyici";
                reader.Start();
                StreamWriter writer = new StreamWriter(stream, utf8);
                writer.NewLine = "\n";
                writer.WriteLine(secret);
                writer.Flush();
                while (!Closed)
                {
                    string line;
                    if (!Out.TryTake(out line, 1000)) continue;
                    do writer.WriteLine(line); while (Out.TryTake(out line));
                    writer.Flush();
                }
            }
            catch (Exception) { }
            Close();
        }

        private static void Listen(StreamReader reader)
        {
            try
            {
                string line;
                while ((line = reader.ReadLine()) != null) In.Enqueue(line);
            }
            catch (Exception) { }
            Close();
        }
    }
}
