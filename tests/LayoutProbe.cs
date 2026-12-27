// Disposable Win32 windows. Optional sibling .trace, .guard, .slow, .pair
// files enable test-only features. No system hook, process control or network.
using System;
using System.Windows.Forms;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Diagnostics;
using System.Runtime.InteropServices;

class LayoutProbe : Form {
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern void NotifyWinEvent(uint evt,IntPtr h,int obj,int child);
    // End-of-gesture event for a resize or move of this fixture only.
    void Gesture(bool enlarge) {
        Activate();
        var area=Screen.FromControl(this).WorkingArea;
        NotifyWinEvent(10,Handle,0,0);
        Bounds = new Rectangle(area.X+26,area.Y+133,enlarge ? area.Width-55 : 780,644);
        NotifyWinEvent(11,Handle,0,0);
    }
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string cls, string name);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint owner);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int w,int hgt,uint flags);
    // In demo mode place this disposable form beneath our own Dock briefly.
    // Never reposition a foreign HWND. A timer releases it even if the runner fails.
    void PhotoLayer() {
        var dock=FindWindow("Tauri Window","Aether Dock");
        uint owner;
        if(dock==IntPtr.Zero || GetWindowThreadProcessId(dock,out owner)==0)return;
        try {
            var path=Process.GetProcessById((int)owner).MainModule.FileName;
            if(!String.Equals(path,Path.Combine(Path.GetDirectoryName(exe),"aether-desktop.exe"),StringComparison.OrdinalIgnoreCase))return;
        } catch {return;}
        var reset=new Timer {Interval=4200};
        reset.Tick+=delegate {reset.Stop();TopMost=false;reset.Dispose();};
        reset.Start();
        TopMost=true;
        if(curtain) SetWindowPos(Handle,dock,0,0,0,0,0x13);
    }
    static readonly string exe = Application.ExecutablePath;
    static readonly int pid = Process.GetCurrentProcess().Id;
    static readonly bool trace = File.Exists(exe + ".trace");
    static readonly bool guard = File.Exists(exe + ".guard");
    static readonly object gate = new object();
    readonly int slot;
    static readonly string role=Path.GetFileNameWithoutExtension(exe);
    static readonly bool curtain=role=="BackdropProbe";
    protected override CreateParams CreateParams {
        get {var p=base.CreateParams; if(curtain)p.ExStyle |= 0x08000080;return p;}
    }
    protected override bool ShowWithoutActivation {get{return curtain;}}
    readonly Rectangle home;
    bool fullscreen;
    string cause = "external";
    static void Log(int slot, string what) {
        if (!trace) return;
        lock (gate) {
            try {
                File.AppendAllText(exe + ".events.csv",
                    DateTime.UtcNow.ToString("o") + "," + pid + "," + slot + "," + what +
                    "," + GetForegroundWindow().ToInt64() + Environment.NewLine);
            } catch (IOException) {}
        }
    }
    public LayoutProbe(int number, Rectangle rect) {
        slot = number;
        home = rect;
        Text = "Aether Layout Probe " + number;
        StartPosition = FormStartPosition.Manual;
        AutoScaleMode = AutoScaleMode.None;
        Bounds = rect;
        BackColor = role=="WriterProbe" ? Color.FromArgb(62,100,95) :
            role=="LabProbe" ? Color.FromArgb(151,83,53) :
            number == 1 ? Color.FromArgb(35,84,110) : Color.FromArgb(76,50,116);
        if (curtain) {
            Text="Aether Test Backdrop";
            FormBorderStyle=FormBorderStyle.None;
            ShowInTaskbar=false;
            Bounds=Screen.PrimaryScreen.WorkingArea;
            var lifetime=new Timer{Interval=45000};
            lifetime.Tick+=delegate{lifetime.Stop();Close();};
            lifetime.Start();
        }
        ForeColor = Color.White;
        DoubleBuffered = true;
        KeyPreview = true;
        Shown += delegate {
            Log(slot, "shown-" + Handle.ToInt64());
            // Only this disposable test form responds. No global input,
            // process termination, external window handle or command execution.
            if (trace && guard) {
                var timer = new Timer { Interval = 90 };
                var control = exe + "." + slot + ".test";
                string previous = File.Exists(control) ? File.ReadAllText(control) : "";
                timer.Tick += delegate {
                    try {
                        if (!File.Exists(control)) return;
                        var message = File.ReadAllText(control);
                        if (message == previous || message.Length < 3) return;
                        var parts = message.Split('|');
                        if (parts.Length != 2) return;
                        previous = message;
                        switch (parts[1]) {
                            case "reset": OnKeyDown(new KeyEventArgs(Keys.F7)); break;
                            case "move": OnKeyDown(new KeyEventArgs(Keys.F8)); break;
                            case "full": OnKeyDown(new KeyEventArgs(Keys.F11)); Activate(); break;
                            case "front": PhotoLayer(); break;
                            case "activate": Activate(); break;
                            case "min": WindowState = FormWindowState.Minimized; break;
                            case "left": Gesture(false); break;
                            case "enlarge": Gesture(true); break;
                            case "max": WindowState = FormWindowState.Maximized; break;
                            case "hide": Hide(); break;
                            case "show": Show(); break;
                            case "retitle": Text = "Aether Layout Probe " + (slot+2); break;
                            case "finish": timer.Stop(); cause = "test-finished"; Close(); break;
                            default: return;
                        }
                        Log(slot, "test-" + parts[1]);
                    } catch (IOException) {}
                };
                FormClosed += delegate {timer.Dispose();};
                timer.Start();
            }
        };
        FormClosing += delegate(object s, FormClosingEventArgs e) {
            Log(slot, "closing-" + cause + "-" + e.CloseReason);
        };
        FormClosed += delegate { Log(slot, "closed"); };
    }
    protected override void WndProc(ref Message m) {
        if (m.Msg == 0x10) Log(slot, "WM_CLOSE");
        if (m.Msg == 0x112 && ((long)m.WParam & 0xfff0) == 0xf060) Log(slot, "SC_CLOSE");
        base.WndProc(ref m);
    }
    protected override void OnPaint(PaintEventArgs e) {
        if(curtain) {
            using(var grad=new LinearGradientBrush(ClientRectangle,Color.FromArgb(24,31,57),Color.FromArgb(64,111,129),28f)){
                e.Graphics.FillRectangle(grad,ClientRectangle);
            }
            using(var shape=new SolidBrush(Color.FromArgb(12,240,247,255))) {
                for(int i=0;i<5;i++)e.Graphics.FillEllipse(shape,-Width/4-i*46,Height/2+i*64,Width+Width/4,Height*2);
            }
            return;
        }
        using (var font = new Font("Segoe UI",26)) {
            e.Graphics.DrawString(role+"    /    0"+slot,font,Brushes.White,35,30);
        }
        using (var font = new Font("Segoe UI",13)) {
            e.Graphics.DrawString("F11    Full screen      F8    Move      F7    Reset" +
                (guard ? "      Esc    Guarded" : "      Esc    Close"), font, Brushes.White,38,109);
        }
        e.Graphics.SmoothingMode=SmoothingMode.AntiAlias;
        using (var brush = new SolidBrush(Color.FromArgb(43,255,255,255))) {
            if (role=="LabProbe") {
                for(int i=1;i<=8;i++)e.Graphics.FillEllipse(brush,Width/2-i*45,Height/2-i*45,i*90,i*90);
            } else if (role=="WriterProbe") {
                for (int y=250;y<Height-80;y+=78)e.Graphics.FillRectangle(brush,65,y,Math.Max(80,Width-160-(y%230)),32);
            } else {
                for (int x=0;x<Width;x+=156) {
                    int top=210+((x/156+slot)*137)%470;
                    e.Graphics.FillRectangle(brush,x+40,top,100,Math.Max(1,Height-top));
                }
            }
        }
        base.OnPaint(e);
    }
    protected override void OnKeyDown(KeyEventArgs e) {
        if (e.KeyCode == Keys.Escape) {
            Log(slot, guard ? "Esc-ignored" : "Esc-close");
            if (!guard) { cause = "Esc"; Close(); }
        }
        if (e.KeyCode == Keys.F11) {
            fullscreen = !fullscreen;
            WindowState = FormWindowState.Normal;
            FormBorderStyle = fullscreen ? FormBorderStyle.None : FormBorderStyle.Sizable;
            Bounds = fullscreen ? Screen.FromControl(this).Bounds : home;
        }
        if (e.KeyCode == Keys.F8) { WindowState = FormWindowState.Normal; Bounds = new Rectangle(180*slot,180*slot,760,570); }
        if (e.KeyCode == Keys.F7) { WindowState = FormWindowState.Normal; Bounds = home; }
        base.OnKeyDown(e);
    }
    [STAThread] static void Main(string[] args) {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        Log(0, "start");
        AppDomain.CurrentDomain.UnhandledException += delegate { Log(0, "unhandled-exception"); };
        AppDomain.CurrentDomain.ProcessExit += delegate { Log(0, "process-exit"); };
        if (File.Exists(exe + ".slow")) System.Threading.Thread.Sleep(7100);
        var r = Screen.PrimaryScreen.WorkingArea;
        var main = new LayoutProbe(1,new Rectangle(r.X+30,r.Y+40,r.Width/2-40,r.Height-100));
        if (Array.IndexOf(args,"--pair") >= 0 || File.Exists(exe + ".pair")) {
            var second = new LayoutProbe(2,new Rectangle(r.X+r.Width/2+14,r.Y+40,r.Width/2-44,r.Height-100));
            main.Shown += delegate { second.Show(); main.Activate(); };
            main.FormClosed += delegate { second.cause = "primary-closed"; second.Close(); };
        }
        Application.Run(main);
        Log(0, "message-loop-end");
    }
}
