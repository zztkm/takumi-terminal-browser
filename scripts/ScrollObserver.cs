// Compiled in-memory by Windows PowerShell. Calibration uses only the dedicated
// window. Timed samples read one visible column, never save screenshots and do
// not ask the application to repaint (no PrintWindow in the measurement).
using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

public static class ScrollObserver {
    [DllImport("user32")] static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
    [DllImport("user32")] static extern bool GetClientRect(IntPtr w, out Rectangle r);
    [DllImport("user32")] static extern bool ClientToScreen(IntPtr w, ref Point pt);
    [DllImport("user32")] static extern IntPtr WindowFromPoint(Point pt);
    [DllImport("user32")] static extern IntPtr GetAncestor(IntPtr w, uint flags);
    [DllImport("user32")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr v);
    [DllImport("gdi32")] static extern int GetDeviceCaps(IntPtr dc,int cap);

    static Rectangle Locate(IntPtr win,int cols,int rows,int cw,int ch) {
        Rectangle r;
        if(!GetClientRect(win,out r) || r.Width<=0 || r.Height<=0 || (long)r.Width*r.Height>20000000) throw new Exception("Bad client rect");
        using(var bmp=new Bitmap(r.Width,r.Height,PixelFormat.Format32bppRgb)){
            using(var g=Graphics.FromImage(bmp)){
                var dc=g.GetHdc();try{if(!PrintWindow(win,dc,3))throw new Exception("PrintWindow failed");}finally{g.ReleaseHdc(dc);}
            }
            var d=bmp.LockBits(r,ImageLockMode.ReadOnly,PixelFormat.Format32bppRgb);
            var a=new byte[d.Stride*r.Height];int stride=d.Stride;
            try{Marshal.Copy(d.Scan0,a,0,a.Length);}finally{bmp.UnlockBits(d);}
            var left=Rectangle.Empty;var right=Rectangle.Empty;
            for(int y=0;y<r.Height;y++) for(int x=0,i=y*stride;x<r.Width;x++,i+=4){
                if(a[i]!=193)continue;
                if(a[i+1]==13 && a[i+2]==251) Grow(ref left,x,y);
                if(a[i+1]==241 && a[i+2]==13) Grow(ref right,x,y);
            }
            if(left.Size!=new Size(cw,ch)||right.Size!=left.Size||right.Left-left.Right!=(cols-2)*cw||right.Top-left.Bottom!=(rows-2)*ch)throw new Exception("Cannot calibrate marked cell corners: "+left+" / "+right);
            return Rectangle.FromLTRB(left.Right,left.Bottom,right.Left,right.Top);
        }
    }
    static void Grow(ref Rectangle r,int x,int y){if(r.IsEmpty)r=new Rectangle(x,y,1,1);else r=Rectangle.Union(r,new Rectangle(x,y,1,1));}
    static int Digit(int v){int n=(v-32+12)/24;return n>=0 && n<8 && Math.Abs(v-(32+24*n))<=2?n:-1;}
    static int Id(Color c){int r=Digit(c.R),g=Digit(c.G),b=Digit(c.B);return Math.Min(Math.Min(r,g),b)<0?-1:r+8*g+64*b;}
    static bool Owned(IntPtr w,int x,int y){return GetAncestor(WindowFromPoint(new Point(x,y)),2)==w;}
    // Record acquisition intervals, not fabricated exact present timestamps.
    public static string Run(IntPtr win,Process child,int cols,int rows,int cw,int ch,string csv){
        var old=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try{
            Rectangle roi=Locate(win,cols,rows,cw,ch);Point origin=new Point(0,0);
            if(!ClientToScreen(win,ref origin))throw new Exception("No window origin");
            int x=origin.X+roi.Left+Math.Max(1,16*roi.Width/1920),y=origin.Y+roi.Top;
            int[] ys={8*roi.Height/1080,540*roi.Height/1080,1072*roi.Height/1080};
            int hz;
            using(var g=Graphics.FromHwnd(win)){var h=g.GetHdc();try{hz=GetDeviceCaps(h,116);}finally{g.ReleaseHdc(h);}}
            using(var bmp=new Bitmap(1,roi.Height,PixelFormat.Format32bppRgb))
            using(var g=Graphics.FromImage(bmp))
            using(var log=new StreamWriter(new FileStream(csv,FileMode.CreateNew,FileAccess.Write,FileShare.Read))){
                log.WriteLine("begin_ms,end_ms,top,middle,bottom"); var clock=Stopwatch.StartNew();double next=0;
                while(!child.HasExited && clock.Elapsed.TotalSeconds<45){
                    // A moved/obscured sampling site is an invalid trial, not a dropped frame.
                    Point now=new Point();if(!ClientToScreen(win,ref now)||now!=origin)throw new Exception("Window moved");
                    foreach(int k in ys)if(!Owned(win,x,y+k))throw new Exception("Sampling site is not on test window");
                    double a=clock.Elapsed.TotalMilliseconds;
                    g.CopyFromScreen(x,y,0,0,bmp.Size,CopyPixelOperation.SourceCopy);
                    var t=Id(bmp.GetPixel(0,ys[0]));var m=Id(bmp.GetPixel(0,ys[1]));var b=Id(bmp.GetPixel(0,ys[2]));
                    double z=clock.Elapsed.TotalMilliseconds;
                    log.WriteLine(string.Format(CultureInfo.InvariantCulture,"{0:F3},{1:F3},{2},{3},{4}",a,z,t,m,b));
                    next=Math.Max(next+6.25,z); // target 160 samples/s, never backfill samples
                    while(clock.Elapsed.TotalMilliseconds<next){if(next-clock.Elapsed.TotalMilliseconds>2)Thread.Sleep(1);else Thread.SpinWait(64);}
                }
                if(!child.HasExited)throw new Exception("Capture timeout");
            }
            return string.Format("roi={0}x{1} device_hz={2}",roi.Width,roi.Height,hz);
        }finally{if(old!=IntPtr.Zero)SetThreadDpiAwarenessContext(old);}
    }
}
