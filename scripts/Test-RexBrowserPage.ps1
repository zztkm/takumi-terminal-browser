# Sample the dedicated Rex GUI, not the WebView2 backing window or the desktop.
param([Parameter(Mandatory)][int]$RexPid,[Parameter(Mandatory)][ValidateSet('home','reader','footer')][string]$Expected,[string]$NewHomePreview)
$ErrorActionPreference='Stop'
$p=Get-Process -Id $RexPid
if($p.ProcessName -ne 'rex' -or !$p.MainWindowHandle){throw 'Expected the dedicated Rex GUI PID'}
if($NewHomePreview -and ($Expected -ne 'home' -or (Test-Path $NewHomePreview))){throw 'Preview only supports the built-in home at a new path'}
if(!('RexBrowserPixel' -as [type])){Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
public static class RexBrowserPixel {
    [DllImport("user32")]static extern bool PrintWindow(IntPtr w,IntPtr dc,uint flags);
    [DllImport("user32")]static extern bool GetClientRect(IntPtr w,out Rectangle r);
    [DllImport("user32")]static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    public static int[] Measure(IntPtr win,string save){
        var old=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try{Rectangle r;if(!GetClientRect(win,out r)||r.Width<1||r.Height<1||(long)r.Width*r.Height>20000000)throw new Exception("Invalid client rect");
            using(var b=new Bitmap(r.Width,r.Height,PixelFormat.Format32bppRgb)){
                using(var g=Graphics.FromImage(b)){var dc=g.GetHdc();try{if(!PrintWindow(win,dc,3))throw new Exception("PrintWindow failed");}finally{g.ReleaseHdc(dc);}}
                var d=b.LockBits(r,ImageLockMode.ReadOnly,b.PixelFormat);int stride=d.Stride;var a=new byte[stride*r.Height];
                try{Marshal.Copy(d.Scan0,a,0,a.Length);}finally{b.UnlockBits(d);}
                var counts=new int[3];int x0=r.Right,x1=0,y0=r.Bottom,y1=0;
                for(int y=0;y<r.Height;y++)for(int x=0,i=y*stride;x<r.Width;x++,i+=4){
                    int rgb=a[i+2]*65536+a[i+1]*256+a[i];
                    if(rgb==0x145580)counts[0]++;if(rgb==0x167347)counts[1]++;if(rgb==0xdda848)counts[2]++;
                    if(rgb==0x145580||rgb==0xf3f5f1){x0=Math.Min(x0,x);x1=Math.Max(x1,x);y0=Math.Min(y0,y);y1=Math.Max(y1,y);}
                }
                if(!String.IsNullOrEmpty(save)){
                    if(counts[0]<10000||counts[1]>1000||x1-x0<200)throw new Exception("Not the home fixture");
                    using(var crop=b.Clone(new Rectangle(x0,y0,x1-x0+1,Math.Min(640,y1-y0+1)),b.PixelFormat))
                    using(var f=new FileStream(save,FileMode.CreateNew))crop.Save(f,ImageFormat.Png);
                }return counts;
            }
        }finally{if(old!=IntPtr.Zero)SetThreadDpiAwarenessContext(old);}
    }
}
"@}
$c=[RexBrowserPixel]::Measure($p.MainWindowHandle,$NewHomePreview)
$i=@('home','reader','footer').IndexOf($Expected)
[pscustomobject]@{expected=$Expected;home_pixels=$c[0];reader_pixels=$c[1];footer_pixels=$c[2];match=($c[$i] -gt 10000)} | ConvertTo-Json -Compress
if($c[$i] -le 10000){exit 2}
