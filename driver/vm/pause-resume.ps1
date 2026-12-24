<#
.SYNOPSIS
    Pauses and resumes one stream many times and checks the driver's position. Runs in the guest.

.DESCRIPTION
    Opens a Pattie endpoint in WASAPI's exclusive mode, where the position an app
    reads is the driver's own, then stops and starts the stream -Pauses times
    without a reset. Prints:

      drift:      how far the position is ahead of the packets (ms), each packet being
                  one event. Between 0 and one packet when right.
      lost:       time the stream ran for which no packet came (ms). Under a packet
                  when a resumed packet has only its rest to go; about half a packet
                  more per pause when it starts over.
      backwards:  times the position was lower than one read before it, and the
                  largest such step. Read by a second thread, also during a stop.
                  Speakers only.
      clock:      how far each (position, time) pair is from a steady clock (us).
                  Speakers only.
      heard:      the loudest sample of the recording. Mics only. Works with nobody signed
                  in, when Windows silences shared recordings.
      first:      how long the first packet after a resume took (ms).

    Keep the Device's app running: `pattie-cli mic` or `pattie-cli speaker`.
#>
[CmdletBinding()]
param(
    [string]$Name = 'Agent Mic',
    [ValidateSet('mic', 'speaker')][string]$Kind = 'mic',
    [int]$Pauses = 20,
    [int]$RunMs = 400
)
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;

namespace PattiePause {
    [StructLayout(LayoutKind.Sequential)] public struct PropertyKey { public Guid fmtid; public int pid; }
    [StructLayout(LayoutKind.Sequential)] public struct PropVariant { public ushort vt; ushort r1, r2, r3; public IntPtr p; public IntPtr p2; }

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceEnumerator { void EnumAudioEndpoints(int flow, uint mask, out IMMDeviceCollection devices); }
    [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceCollection { void GetCount(out uint count); void Item(uint index, out IMMDevice device); }
    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDevice {
        void Activate(ref Guid iid, uint ctx, IntPtr p, [MarshalAs(UnmanagedType.IUnknown)] out object o);
        void OpenPropertyStore(uint access, out IPropertyStore store);
    }
    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore {
        void GetCount(out uint n); void GetAt(uint i, out PropertyKey k); void GetValue(ref PropertyKey k, out PropVariant v);
    }
    [ComImport, Guid("1CB9AD4C-DBFA-4C32-B178-C2F568A703B2"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioClient {
        [PreserveSig] int Initialize(int share, uint flags, long buffer, long period, IntPtr format, IntPtr session);
        void GetBufferSize(out uint frames);
        void GetStreamLatency(out long latency);
        void GetCurrentPadding(out uint padding);
        [PreserveSig] int IsFormatSupported(int share, IntPtr format, IntPtr closest);
        void GetMixFormat(out IntPtr format);
        void GetDevicePeriod(out long def, out long min);
        void Start(); void Stop(); void Reset();
        void SetEventHandle(IntPtr handle);
        void GetService(ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object o);
    }
    [ComImport, Guid("C8ADBD64-E71E-48A0-A4DE-185C395CD317"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioCaptureClient {
        [PreserveSig] int GetBuffer(out IntPtr data, out uint frames, out uint flags, out ulong position, out ulong qpc);
        void ReleaseBuffer(uint frames);
        void GetNextPacketSize(out uint frames);
    }
    [ComImport, Guid("F294ACFC-3146-4483-A7BF-ADDCA7C260E2"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioRenderClient { void GetBuffer(uint frames, out IntPtr data); void ReleaseBuffer(uint frames, uint flags); }
    [ComImport, Guid("CD63314F-3FBA-4A1B-812C-EF96358728E7"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioClock {
        void GetFrequency(out ulong frequency);
        void GetPosition(out ulong position, out ulong qpc);
        void GetCharacteristics(out uint c);
    }
    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumerator { }

    struct Reading { public double Frames; public double Seconds; public int Run; }

    public class Tester {
        [DllImport("ole32.dll")] static extern int PropVariantClear(ref PropVariant v);
        static readonly PropertyKey FriendlyName = new PropertyKey { fmtid = new Guid("A45C254E-DF1C-4EFD-8020-67D146A850E0"), pid = 14 };
        static readonly PropertyKey DeviceFormat = new PropertyKey { fmtid = new Guid("F19F064D-082C-4E27-BC73-6882A1BB8E4C"), pid = 0 };
        public readonly List<string> Lines = new List<string>();
        public Exception Failure;
        volatile int run = -1; // the run now in progress, -1 while stopped
        volatile bool done;

        public void Test(string wanted, bool speaker, int pauses, int runMs) {
            var t = new Thread(() => { try { Go(wanted, speaker, pauses, runMs); } catch (Exception x) { Failure = x; } });
            t.SetApartmentState(ApartmentState.MTA); t.Priority = ThreadPriority.Highest; t.Start(); t.Join();
        }

        static IMMDevice Find(string wanted, int flow) {
            for (int tries = 0; tries < 60; tries++) {
                var e = (IMMDeviceEnumerator)new MMDeviceEnumerator();
                IMMDeviceCollection all; e.EnumAudioEndpoints(flow, 1, out all);
                uint n; all.GetCount(out n);
                for (uint i = 0; i < n; i++) {
                    IMMDevice d; all.Item(i, out d);
                    IPropertyStore s; d.OpenPropertyStore(0, out s);
                    var key = FriendlyName; PropVariant v; s.GetValue(ref key, out v);
                    string name = v.vt == 31 ? Marshal.PtrToStringUni(v.p) : "?";
                    PropVariantClear(ref v);
                    if (name.IndexOf(wanted, StringComparison.OrdinalIgnoreCase) >= 0) return d;
                }
                Thread.Sleep(1000);
            }
            throw new Exception("no active endpoint named like \"" + wanted + "\"");
        }

        // The endpoint's own format: exclusive mode takes no other, and the engine's mix may have more channels.
        static IntPtr Format(IMMDevice device) {
            IPropertyStore s; device.OpenPropertyStore(0, out s);
            var key = DeviceFormat; PropVariant v; s.GetValue(ref key, out v);
            if (v.vt != 65 /* VT_BLOB */) throw new Exception("the endpoint has no device format");
            return v.p2;
        }

        // Float or PCM16, the two formats a Pattie Device has.
        static double Peak(IntPtr data, int samples, int bits) {
            double peak = 0;
            for (int i = 0; i < samples; i++)
                peak = Math.Max(peak, Math.Abs(bits == 16 ? Marshal.ReadInt16(data, i * 2) / 32768.0
                    : BitConverter.ToSingle(BitConverter.GetBytes(Marshal.ReadInt32(data, i * 4)), 0)));
            return peak;
        }

        static object Service(IAudioClient client, Type type) {
            Guid iid = type.GUID; object o; client.GetService(ref iid, out o); return o;
        }

        void Go(string wanted, bool speaker, int pauses, int runMs) {
            var device = Find(wanted, speaker ? 0 : 1);
            Guid iid = typeof(IAudioClient).GUID; object o;
            device.Activate(ref iid, 23, IntPtr.Zero, out o);
            var client = (IAudioClient)o;
            IntPtr format = Format(device);
            int rate = Marshal.ReadInt32(format, 4), channels = Marshal.ReadInt16(format, 2);
            long period, min; client.GetDevicePeriod(out period, out min);
            int hr = client.Initialize(1, 0x00040000, period, period, format, IntPtr.Zero);
            if (hr == unchecked((int)0x88890019)) { // buffer size not aligned: ask again with an aligned one
                uint aligned; client.GetBufferSize(out aligned);
                period = (long)(1e7 * aligned / rate + 0.5);
                device.Activate(ref iid, 23, IntPtr.Zero, out o);
                client = (IAudioClient)o;
                hr = client.Initialize(1, 0x00040000, period, period, format, IntPtr.Zero);
            }
            if (hr != 0) throw new Exception("exclusive stream refused: 0x" + hr.ToString("X8"));
            uint packet; client.GetBufferSize(out packet);
            var wake = new AutoResetEvent(false);
            client.SetEventHandle(wake.SafeWaitHandle.DangerousGetHandle());
            var clock = (IAudioClock)Service(client, typeof(IAudioClock));
            var capture = speaker ? null : (IAudioCaptureClient)Service(client, typeof(IAudioCaptureClient));
            var render = speaker ? (IAudioRenderClient)Service(client, typeof(IAudioRenderClient)) : null;
            ulong frequency; clock.GetFrequency(out frequency);
            double toFrames = (double)rate / frequency;
            Lines.Add("stream: exclusive, " + rate + " Hz, " + channels + " ch, " + Marshal.ReadInt16(format, 14) + "-bit, packets of " + packet + " frames");

            var readings = new List<Reading>();
            int back = 0; double worstBack = 0;
            var watcher = new Thread(() => {
                double last = 0;
                while (!done) {
                    int during = run; ulong p, q; clock.GetPosition(out p, out q);
                    double at = p * toFrames;
                    if (at < last) { back++; worstBack = Math.Max(worstBack, last - at); }
                    last = at;
                    if (q != 0 && during >= 0 && during == run) readings.Add(new Reading { Frames = at, Seconds = q / 1e7, Run = during });
                    Thread.SpinWait(2000);
                }
            });
            watcher.SetApartmentState(ApartmentState.MTA);

            IntPtr data; uint got, flags; ulong pos, qpc; double heard = 0; int bits = Marshal.ReadInt16(format, 14);
            if (speaker) { render.GetBuffer(packet, out data); render.ReleaseBuffer(packet, 2); }
            long packets = 0; int timeouts = 0; double ran = 0;
            var drifts = new List<double>(); var firsts = new List<double>();
            var pauseLength = new Random(1);
            // Speakers only: during exclusive recording from a Pattie mic, a second thread asking
            // for the position crashes this process. A race in Windows' own audiokse.dll.
            if (speaker) watcher.Start();
            for (int i = 0; i <= pauses; i++) {
                var sw = Stopwatch.StartNew();
                double from = sw.Elapsed.TotalMilliseconds;
                client.Start(); run = i;
                bool first = true;
                while (sw.ElapsedMilliseconds < runMs) {
                    if (!wake.WaitOne(100)) { timeouts++; continue; }
                    if (first) { firsts.Add(sw.Elapsed.TotalMilliseconds); first = false; }
                    packets++;
                    if (speaker) { render.GetBuffer(packet, out data); render.ReleaseBuffer(packet, 2); }
                    else if (capture.GetBuffer(out data, out got, out flags, out pos, out qpc) == 0) {
                        heard = Math.Max(heard, Peak(data, (int)got * channels, bits)); capture.ReleaseBuffer(got);
                    }
                }
                // The loop ends as a packet does: stop at a random point of the next one.
                double middle = sw.Elapsed.TotalMilliseconds + pauseLength.NextDouble() * packet * 1000.0 / rate;
                while (sw.Elapsed.TotalMilliseconds < middle) { }
                run = -1; client.Stop();
                ran += sw.Elapsed.TotalMilliseconds - from;
                while (wake.WaitOne(0)) packets++; // one that finished as the stream stopped
                clock.GetPosition(out pos, out qpc);
                drifts.Add((pos * toFrames - packets * (double)packet) * 1000.0 / rate);
                Thread.Sleep(20 + pauseLength.Next(0, 30));
            }
            done = true; if (speaker) watcher.Join();

            double packetMs = packet * 1000.0 / rate;
            Lines.Add(string.Format("packets: {0}, timeouts: {1}", packets, timeouts));
            if (!speaker) Lines.Add(string.Format("heard: peak {0:N3}", heard));
            Lines.Add(string.Format("drift: {0:N1} ms after the first run, {1:N1} ms after {2} pauses (a packet is {3:N1} ms)", drifts[0], drifts[drifts.Count - 1], pauses, packetMs));
            Lines.Add("drift by run: " + string.Join(" ", drifts.ConvertAll(d => d.ToString("N1")).ToArray()));
            Lines.Add(string.Format("lost: {0:N1} ms: ran {1:N1} ms, packets for {2:N1} ms", ran - packets * packetMs, ran, packets * packetMs));
            if (speaker) Lines.Add(string.Format("backwards: {0} times, at most {1:N1} frames", back, worstBack));
            var offsets = new List<double>();
            for (int r = 0; r <= pauses; r++) {
                var mine = readings.FindAll(x => x.Run == r);
                if (mine.Count < 10) continue;
                var gaps = mine.ConvertAll(x => (x.Frames / rate - x.Seconds) * 1e6); gaps.Sort();
                double typical = gaps[gaps.Count / 2];
                foreach (var g in gaps) offsets.Add(Math.Abs(g - typical));
            }
            offsets.Sort();
            if (offsets.Count > 0) Lines.Add(string.Format("clock: {0} readings, off by {1:N1} us (median), {2:N1} (99.9%), {3:N1} (worst)",
                offsets.Count, offsets[offsets.Count / 2], offsets[(int)(offsets.Count * 0.999)], offsets[offsets.Count - 1]));
            firsts.Sort();
            Lines.Add(string.Format("first: packet after {0:N1} to {1:N1} ms, median {2:N1}", firsts[0], firsts[firsts.Count - 1], firsts[firsts.Count / 2]));
        }
    }
}
'@

$tester = New-Object PattiePause.Tester
$tester.Test($Name, $Kind -eq 'speaker', $Pauses, $RunMs)
$tester.Lines
if ($tester.Failure) { "pause-resume failed: $($tester.Failure.Message)"; exit 1 }
