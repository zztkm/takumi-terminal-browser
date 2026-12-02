# Read-only pixel check of a *dedicated test window*. Does not capture the desktop,
# save images, send keys, change DPI awareness of Rex, or change display settings.
param(
    [Parameter(Mandatory)][int]$RexPid,
    [Parameter(Mandatory)][ValidateRange(3,65535)][int]$Columns,
    [Parameter(Mandatory)][ValidateRange(3,65535)][int]$Rows,
    [ValidateSet("either","blue","orange")][string]$Phase="either",
    [switch]$PageHash
)
$ErrorActionPreference = "Stop"
$p = Get-Process -Id $RexPid
if ($p.ProcessName -ine "rex" -or $p.MainWindowHandle -eq 0) {throw "Not a Rex GUI window"}
if (-not ("RexPageObserver" -as [type])) {
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
public static class RexPageObserver {
    [DllImport("user32")] static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32")] static extern bool GetClientRect(IntPtr window, out Rectangle r);
    [DllImport("user32")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
    [DllImport("user32")] public static extern uint GetDpiForWindow(IntPtr window);
    public sealed class Sample {
        public Rectangle Cell, Border;
        public int Blue, Orange;
        public bool Edges;
        public string Hash;
    }
    static bool Near(byte[] bytes,int i,int r,int g,int b) {
        return Math.Abs(bytes[i]-b)<=1 && Math.Abs(bytes[i+1]-g)<=1 && Math.Abs(bytes[i+2]-r)<=1;
    }
    static void Grow(ref Rectangle r,int x,int y) {
        if(r.Width==0) r=new Rectangle(x,y,1,1);
        else if(!r.Contains(x,y)) r=Rectangle.FromLTRB(Math.Min(x,r.Left),Math.Min(y,r.Top),Math.Max(x+1,r.Right),Math.Max(y+1,r.Bottom));
    }
    public static Sample Read(IntPtr window,int columns,int rows,bool hash) {
        IntPtr old=SetThreadDpiAwarenessContext(new IntPtr(-4)); // physical client pixels
        try {
            Rectangle r;
            if(!GetClientRect(window,out r) || r.Width<=0 || r.Height<=0 || (long)r.Width*r.Height>20000000) throw new Exception("Invalid client rectangle");
            using(var bmp=new Bitmap(r.Width,r.Height,PixelFormat.Format32bppRgb)){
                using(var g=Graphics.FromImage(bmp)){
                    var dc=g.GetHdc();
                    try{if(!PrintWindow(window,dc,3)) throw new Exception("PrintWindow failed");}
                    finally{g.ReleaseHdc(dc);}
                }
                var data=bmp.LockBits(r,ImageLockMode.ReadOnly,PixelFormat.Format32bppRgb);
                int stride=data.Stride; var bytes=new byte[stride*r.Height];
                try{Marshal.Copy(data.Scan0,bytes,0,bytes.Length);}finally{bmp.UnlockBits(data);}
                var s=new Sample();
                for(int y=0;y<r.Height;y++) for(int x=0,i=y*stride;x<r.Width;x++,i+=4){
                    if(Near(bytes,i,19,211,117)) Grow(ref s.Border,x,y);
                    else if(Near(bytes,i,251,13,193)) Grow(ref s.Cell,x,y);
                    else if(Near(bytes,i,57,99,219)) s.Blue++;
                    else if(Near(bytes,i,212,100,43)) s.Orange++;
                }
                var box=s.Border; s.Edges=box.Width>=6 && box.Height>=6;
                // Check all sides, not just two extrema that span the bounding box.
                for(int k=1;k<=5 && s.Edges;k++){
                    int x=box.Left+box.Width*k/6,y=box.Top+box.Height*k/6;
                    foreach(var pt in new Point[]{new Point(x,box.Top+1),new Point(x,box.Bottom-2),new Point(box.Left+1,y),new Point(box.Right-2,y)})
                        if(!Near(bytes,pt.Y*stride+pt.X*4,19,211,117)) s.Edges=false;
                }
                // Hash the expected page rectangle, not a crop that shrinks with a damaged border.
                if(hash && s.Cell.Width>0 && s.Cell.Height>0) {
                    var roi=new Rectangle(s.Cell.Right,s.Cell.Bottom,checked((columns-2)*s.Cell.Width),checked((rows-2)*s.Cell.Height));
                    if(r.Contains(roi)) {
                        var rgb=new byte[roi.Width*roi.Height*3];int j=0;
                        for(int y=roi.Top;y<roi.Bottom;y++) for(int x=roi.Left;x<roi.Right;x++){
                            int i=y*stride+x*4;rgb[j++]=bytes[i+2];rgb[j++]=bytes[i+1];rgb[j++]=bytes[i];
                        }
                        using(var sha=System.Security.Cryptography.SHA256.Create())
                            s.Hash=BitConverter.ToString(sha.ComputeHash(rgb)).Replace("-","").ToLowerInvariant();
                    }
                }
                return s;
            }
        }finally{if(old!=IntPtr.Zero) SetThreadDpiAwarenessContext(old);}
    }
}
"@
}
$s = [RexPageObserver]::Read($p.MainWindowHandle,$Columns,$Rows,$PageHash.IsPresent)
$c = $s.Cell; $b = $s.Border
$dx=$b.Left-$c.Left; $dy=$b.Top-$c.Top
$actualPhase = if($s.Blue -gt 0 -and !$s.Orange){"blue"}elseif($s.Orange -gt 0 -and !$s.Blue){"orange"}else{"mixed-or-absent"}
$ok = $c.Width -gt 0 -and $c.Height -gt 0 -and $s.Edges -and $dx -eq $c.Width -and $dy -eq $c.Height -and $b.Width -eq ($Columns-2)*$c.Width -and $b.Height -eq ($Rows-2)*$c.Height -and ($PageHash -or ($actualPhase -ne "mixed-or-absent" -and ($Phase -eq "either" -or $Phase -eq $actualPhase)))
if ($PageHash) {
    if (!$ok -or !$s.Hash) {throw 'Page hash unavailable: marker/geometry/edge check failed'}
    [pscustomobject]@{grid="$($Columns)x$Rows"; marker="$($c.Width)x$($c.Height)"; roi="$($b.Width)x$($b.Height)"; sha256=$s.Hash} | ConvertTo-Json -Compress
    return
}
[pscustomobject]@{ dpi=[RexPageObserver]::GetDpiForWindow($p.MainWindowHandle); grid="$($Columns)x$Rows"; marker="$($c.Width)x$($c.Height)"; offset="$($dx)x$dy"; border="$($b.Width)x$($b.Height)"; edges=$s.Edges; phase=$actualPhase; match=[bool]$ok } | ConvertTo-Json -Compress
if (!$ok) {exit 2}
