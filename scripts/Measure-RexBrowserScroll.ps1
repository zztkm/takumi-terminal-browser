# Sample visible scroll positions in the Rex tab the user selected. No input injection.
param([Parameter(Mandatory)][int]$RexPid,
      [Parameter(Mandatory)][string]$NewSamplesCsv,
      [ValidateRange(3,60)][int]$Seconds=8,
      [ValidateRange(0,30)][int]$DelaySeconds=3)
$ErrorActionPreference='Stop'
$p=Get-Process -Id $RexPid
if($p.ProcessName -ne 'rex' -or !$p.MainWindowHandle){throw 'Expected the visible Rex GUI PID'}
$csv=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($NewSamplesCsv)
if(Test-Path -LiteralPath $csv){throw 'The sample CSV must not already exist'}
if(!('RexBrowserScroll' -as [type])){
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
public static class RexBrowserScroll {
    const int Left=0xfb0dc1,Right=0x0df1c1;
    [DllImport("user32")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr v);
    [DllImport("user32")] static extern bool GetClientRect(IntPtr w,out Rectangle r);
    [DllImport("user32")] static extern bool ClientToScreen(IntPtr w,ref Point p);
    [DllImport("user32")] static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32")] static extern IntPtr GetAncestor(IntPtr w,uint flags);
    public sealed class Result {
        public int Samples,BadSamples,VisibleChanges,FirstScrollY=-1,LastScrollY=-1,ClientWidth,ClientHeight;
        public double Seconds,SampleHz,MaxSampleGapMs;
        public double? ChangeGapP95Ms;
    }
    static bool Owns(IntPtr win,Point p){return GetAncestor(WindowFromPoint(p),2)==win;}
    static int Rgb(Color c){return c.ToArgb()&0xffffff;}
    static void Grow(ref Rectangle r,int x,int y){
        var pixel=new Rectangle(x,y,1,1);r=r.IsEmpty?pixel:Rectangle.Union(r,pixel);
    }
    static Rectangle FindMarker(Bitmap b){
        var bounds=new Rectangle(Point.Empty,b.Size);
        var data=b.LockBits(bounds,ImageLockMode.ReadOnly,b.PixelFormat);
        var row=new int[b.Width];var left=Rectangle.Empty;var right=Rectangle.Empty;
        try{
            for(int y=0;y<b.Height;y++){
                Marshal.Copy(IntPtr.Add(data.Scan0,y*data.Stride),row,0,b.Width);
                for(int x=0;x<b.Width;x++){
                    int color=row[x]&0xffffff;
                    if(color==Left)Grow(ref left,x,y);
                    if(color==Right)Grow(ref right,x,y);
                }
            }
        }finally{b.UnlockBits(data);}
        if(left.IsEmpty||left.Size!=right.Size||left.Top!=right.Top||right.Left-left.Left!=4*left.Width)
            throw new Exception("Select the visible input-latency.html?stress=1&probe=1 tab before sampling");
        return left;
    }
    static int Decode(Bitmap b,int w){
        if(Rgb(b.GetPixel(0,0))!=Left||Rgb(b.GetPixel(4*w,0))!=Right)return -1;
        int lo=Rgb(b.GetPixel(w,0)),hi=Rgb(b.GetPixel(2*w,0));
        if((lo>>8)!=0x3355||(hi>>8)!=0x5522)return -1;
        lo&=255;hi&=255;
        return Rgb(b.GetPixel(3*w,0))==(((lo^0xa5)<<16)|((hi^0x5a)<<8)|0xc3)?lo|(hi<<8):-1;
    }
    public static Result Run(IntPtr win,string file,int seconds){
        var old=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try{
            Point origin=Point.Empty;Rectangle bounds;
            if(!ClientToScreen(win,ref origin)||!GetClientRect(win,out bounds)||bounds.Width<1||bounds.Height<1||(long)bounds.Width*bounds.Height>20000000)
                throw new Exception("Invalid Rex window");
            Rectangle tile;
            using(var b=new Bitmap(bounds.Width,bounds.Height,PixelFormat.Format32bppRgb)){
                using(var g=Graphics.FromImage(b))g.CopyFromScreen(origin,Point.Empty,b.Size);
                tile=FindMarker(b);
            }
            int w=tile.Width;
            var p=new Point(origin.X+tile.Left+w/2,origin.Y+tile.Top+tile.Height/2);
            var q=new Point(p.X+4*w,p.Y);
            var result=new Result{ClientWidth=bounds.Width,ClientHeight=bounds.Height};
            var gaps=new List<double>();
            using(var b=new Bitmap(4*w+1,1,PixelFormat.Format32bppRgb))
            using(var g=Graphics.FromImage(b))
            using(var csv=new StreamWriter(new FileStream(file,FileMode.CreateNew))){
                csv.WriteLine("begin_ms,end_ms,scroll_y");
                var clock=Stopwatch.StartNew();double first=0,previous=0,next=0,lastChange=-1;
                while(clock.Elapsed.TotalSeconds<seconds){
                    Point now=Point.Empty;Rectangle rect;
                    if(!ClientToScreen(win,ref now)||now!=origin||!GetClientRect(win,out rect)||rect!=bounds||!Owns(win,p)||!Owns(win,q))
                        throw new Exception("Rex moved, resized or was obscured during acquisition");
                    double begin=clock.Elapsed.TotalMilliseconds;
                    g.CopyFromScreen(p,Point.Empty,b.Size,CopyPixelOperation.SourceCopy);
                    int y=Decode(b,w);double end=clock.Elapsed.TotalMilliseconds;
                    if(y<0)result.BadSamples++;
                    else{
                        if(result.FirstScrollY<0)result.FirstScrollY=y;
                        else if(y!=result.LastScrollY){
                            if(lastChange>=0)gaps.Add(end-lastChange);
                            lastChange=end;result.VisibleChanges++;
                        }
                        result.LastScrollY=y;
                    }
                    if(result.Samples++==0)first=end;
                    else result.MaxSampleGapMs=Math.Max(result.MaxSampleGapMs,end-previous);
                    previous=end;
                    csv.WriteLine(string.Format(CultureInfo.InvariantCulture,"{0:F3},{1:F3},{2}",begin,end,y));
                    next=Math.Max(next+6.25,end);
                    while(clock.Elapsed.TotalMilliseconds<next){
                        if(next-clock.Elapsed.TotalMilliseconds>2)Thread.Sleep(1);else Thread.SpinWait(64);
                    }
                }
                result.Seconds=(previous-first)/1000;
                if(result.Seconds>0)result.SampleHz=(result.Samples-1)/result.Seconds;
                if(gaps.Count!=0){
                    gaps.Sort();result.ChangeGapP95Ms=gaps[(int)Math.Ceiling(.95*gaps.Count)-1];
                }
                return result;
            }
        }finally{if(old!=IntPtr.Zero)SetThreadDpiAwarenessContext(old);}
    }
}
'@
}
if($DelaySeconds){
    Write-Host "Select the Rex scroll probe tab within $DelaySeconds seconds, then scroll during the $Seconds-second sample."
    Start-Sleep -Seconds $DelaySeconds
}
$r=[RexBrowserScroll]::Run($p.MainWindowHandle,$csv,$Seconds)
$r | ConvertTo-Json -Compress
if($r.BadSamples -gt [math]::Floor($r.Samples/200.0) -or $r.SampleHz -lt 60 -or $r.MaxSampleGapMs -gt 50){
    throw 'Invalid marker or inadequate sampling cadence'
}
if($r.VisibleChanges -lt 2){throw 'Not enough distinct visible scroll positions'}
