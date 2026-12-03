# Count distinct page counters on the visible Rex window, not submitted terminal frames.
param([Parameter(Mandatory)][int]$RexPid,
      [ValidateSet('idle','editing')][string]$ExpectedFocus='idle',
      [ValidateRange(5,60)][int]$Seconds=10,
      [string]$NewSamplesCsv)
$ErrorActionPreference='Stop'
$p=Get-Process -Id $RexPid
if($p.ProcessName -ne 'rex' -or !$p.MainWindowHandle){throw 'Expected the dedicated Rex GUI PID'}
if(!('RexBrowserFps' -as [type])){
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
public static class RexBrowserFps {
    const int Left=0xfb0dc1, Idle=0x0df1c1, Editing=0xf10dbd;
    [DllImport("user32")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32")] static extern bool GetClientRect(IntPtr w,out Rectangle r);
    [DllImport("user32")] static extern bool ClientToScreen(IntPtr w,ref Point p);
    [DllImport("user32")] static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32")] static extern IntPtr GetAncestor(IntPtr w,uint flags);
    public sealed class Result {
        public double Seconds, DisplayFps, SourceCounterHz, FrameGapP95Ms, SampleHz, MaxSampleGapMs;
        public int VisibleChanges, SourceAdvance, Samples, BadSamples;
    }
    static void Grow(ref Rectangle r,int x,int y){
        var pixel=new Rectangle(x,y,1,1);
        r=r.IsEmpty?pixel:Rectangle.Union(r,pixel);
    }
    static Rectangle Locate(Rectangle bounds,Point origin,int guard){
        using(var b=new Bitmap(bounds.Width,bounds.Height,PixelFormat.Format32bppRgb)){
            using(var g=Graphics.FromImage(b))g.CopyFromScreen(origin,Point.Empty,b.Size);
            var data=b.LockBits(bounds,ImageLockMode.ReadOnly,b.PixelFormat);
            var row=new int[b.Width];var left=Rectangle.Empty;var right=Rectangle.Empty;
            try{
                for(int y=0;y<b.Height;y++){
                    Marshal.Copy(IntPtr.Add(data.Scan0,y*data.Stride),row,0,b.Width);
                    for(int x=0;x<b.Width;x++){
                        int color=row[x]&0xffffff;
                        if(color==Left)Grow(ref left,x,y);
                        if(color==guard)Grow(ref right,x,y);
                    }
                }
            }finally{b.UnlockBits(data);}
            if(left.IsEmpty||left.Size!=right.Size||right.Top!=left.Top||right.Left-left.Left!=3*left.Width)
                throw new Exception("Expected the fps.html color markers and requested focus state: "+left+" / "+right);
            return left;
        }
    }
    static int ColorId(Color c){
        int r=c.R-16,g=c.G-16,b=c.B-16;
        if(r<0||g<0||b<0||r>210||g>210||b>210||r%14!=0||g%14!=0||b%14!=0)return -1;
        return r/14+16*(g/14)+256*(b/14);
    }
    static int Decode(Bitmap b,int cell,int guard){
        if((b.GetPixel(0,0).ToArgb()&0xffffff)!=Left || (b.GetPixel(3*cell,0).ToArgb()&0xffffff)!=guard)return -1;
        int n=ColorId(b.GetPixel(cell,0)),check=ColorId(b.GetPixel(2*cell,0));
        return n>=0 && (n^0xa5b)==check?n:-1;
    }
    static bool Owns(IntPtr win,Point p){return GetAncestor(WindowFromPoint(p),2)==win;}
    public static Result Sample(IntPtr win,bool editing,int seconds,string csv){
        var old=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try{
            Rectangle bounds;Point origin=Point.Empty;
            if(!GetClientRect(win,out bounds)||bounds.Width<1||bounds.Height<1||(long)bounds.Width*bounds.Height>20000000||!ClientToScreen(win,ref origin))
                throw new Exception("Invalid test window");
            int guard=editing?Editing:Idle;
            var tile=Locate(bounds,origin,guard);int w=tile.Width;
            var p=new Point(origin.X+tile.Left+w/2,origin.Y+tile.Top+tile.Height/2);
            var q=new Point(p.X+3*w,p.Y);
            var result=new Result();var changes=new List<double>();
            using(var b=new Bitmap(3*w+1,1,PixelFormat.Format32bppRgb))
            using(var g=Graphics.FromImage(b))
            using(var log=String.IsNullOrEmpty(csv)?null:new StreamWriter(new FileStream(csv,FileMode.CreateNew))){
                if(log!=null)log.WriteLine("begin_ms,end_ms,counter");
                var clock=Stopwatch.StartNew();double previous=0,first=0,next=0;int last=-1;
                while(clock.Elapsed.TotalSeconds<seconds){
                    Point now=Point.Empty;Rectangle rect;
                    if(!ClientToScreen(win,ref now)||now!=origin||!GetClientRect(win,out rect)||rect!=bounds||!Owns(win,p)||!Owns(win,q))
                        throw new Exception("Rex moved, resized or was obscured during acquisition");
                    double begin=clock.Elapsed.TotalMilliseconds;
                    g.CopyFromScreen(p,Point.Empty,b.Size,CopyPixelOperation.SourceCopy);
                    int n=Decode(b,w,guard);
                    double end=clock.Elapsed.TotalMilliseconds;
                    if(result.Samples++==0)first=end;
                    else result.MaxSampleGapMs=Math.Max(result.MaxSampleGapMs,end-previous);
                    previous=end;
                    if(log!=null)log.WriteLine(string.Format(CultureInfo.InvariantCulture,"{0:F3},{1:F3},{2}",begin,end,n));
                    if(n<0)result.BadSamples++;
                    else if(last<0)changes.Add(end);
                    else if(n!=last){
                        int advance=(n-last+4096)&4095;
                        if(advance>=2048)throw new Exception("Displayed counter moved backward");
                        result.SourceAdvance+=advance;changes.Add(end);
                    }
                    if(n>=0)last=n;
                    next=Math.Max(next+6.25,end);
                    while(clock.Elapsed.TotalMilliseconds<next){
                        if(next-clock.Elapsed.TotalMilliseconds>2)Thread.Sleep(1);else Thread.SpinWait(64);
                    }
                }
                result.Seconds=(previous-first)/1000;
                result.SampleHz=(result.Samples-1)/result.Seconds;
                if(changes.Count<2)throw new Exception("Not enough distinct visible frames");
                result.VisibleChanges=changes.Count-1;
                result.DisplayFps=result.VisibleChanges/result.Seconds;
                result.SourceCounterHz=1000*result.SourceAdvance/(changes[changes.Count-1]-changes[0]);
                var gaps=new List<double>();
                for(int i=1;i<changes.Count;i++)gaps.Add(changes[i]-changes[i-1]);
                gaps.Sort();result.FrameGapP95Ms=gaps[(int)Math.Ceiling(.95*gaps.Count)-1];
            }
            return result;
        }finally{if(old!=IntPtr.Zero)SetThreadDpiAwarenessContext(old);}
    }
}
'@
}
$csv=if($NewSamplesCsv){$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($NewSamplesCsv)}else{''}
$r=[RexBrowserFps]::Sample($p.MainWindowHandle,($ExpectedFocus -eq 'editing'),$Seconds,$csv)
$r | ConvertTo-Json -Compress
# A screen read can straddle a presentation. Report every failed checksum,
# and reject a run if more than one in a thousand reads cannot be decoded.
$badLimit=[math]::Floor($r.Samples/1000.0)
if($r.BadSamples -gt $badLimit -or $r.SampleHz -lt 60 -or $r.MaxSampleGapMs -gt 50){throw 'Invalid marker or inadequate sampling cadence'}
