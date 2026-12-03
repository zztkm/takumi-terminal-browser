# Run against a dedicated Rex GUI showing the bundled home, with the empty form field focused.
# X/Y are client pixels at the upper-left of the W glyph, excluding both caret positions.
param([Parameter(Mandatory)][int]$RexPid,[Parameter(Mandatory)][int]$X,[Parameter(Mandatory)][int]$Y,
      [ValidateRange(2,100)][int]$Pairs=10)
$ErrorActionPreference='Stop'
$p=Get-Process -Id $RexPid
if($p.ProcessName -ne 'rex' -or !$p.MainWindowHandle){throw 'Expected the dedicated Rex GUI PID'}
if(!('RexFormLatency' -as [type])){
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Threading;
public static class RexFormLatency {
    public struct Sample { public string Key; public double Ms; public int Samples; }
    [DllImport("user32")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32")] static extern bool GetClientRect(IntPtr w,out Rectangle r);
    [DllImport("user32")] static extern bool PrintWindow(IntPtr w,IntPtr dc,uint flags);
    [DllImport("user32")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32")] static extern short GetAsyncKeyState(int vk);
    [DllImport("user32")] static extern void keybd_event(byte vk,byte scan,uint flags,UIntPtr extra);
    static void VerifyTarget(IntPtr win){
        if(GetForegroundWindow()!=win || GetAsyncKeyState(0x10)<0 || GetAsyncKeyState(0x11)<0 || GetAsyncKeyState(0x12)<0)
            throw new Exception("The isolated Rex GUI must stay foreground with no modifiers held");
    }
    static void Key(byte vk,uint flags){keybd_event(vk,0,flags,UIntPtr.Zero);}
    static int Ink(IntPtr win,Bitmap bitmap,Graphics g,Rectangle roi){
        IntPtr dc=g.GetHdc();
        try{if(!PrintWindow(win,dc,3))throw new Exception("PrintWindow failed");}
        finally{g.ReleaseHdc(dc);}
        int ink=0;
        for(int y=roi.Top;y<roi.Bottom;y++)for(int x=roi.Left;x<roi.Right;x++){
            Color c=bitmap.GetPixel(x,y);
            if(c.R<145 && c.G<145 && c.B<145)ink++;
        }
        return ink;
    }
    public static Sample[] Measure(IntPtr win,int x,int y,int pairs){
        var old=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try{
            Rectangle bounds;
            if(!GetClientRect(win,out bounds)||bounds.Width<1||bounds.Height<1||(long)bounds.Width*bounds.Height>20000000)
                throw new Exception("Invalid Rex client rectangle");
            var roi=new Rectangle(x,y,12,11);
            if(!bounds.Contains(roi))throw new ArgumentException("Invalid glyph sample region");
            var result=new List<Sample>();
            using(var b=new Bitmap(bounds.Width,bounds.Height,PixelFormat.Format32bppRgb))
            using(var g=Graphics.FromImage(b)){
                VerifyTarget(win);
                if(Ink(win,b,g,roi)>4)throw new Exception("Start with an empty, focused field and an ROI that excludes the caret");
                for(int i=0;i<2*pairs;i++){
                    VerifyTarget(win);
                    bool glyph=(i&1)==0;
                    var t=Stopwatch.StartNew();
                    if(glyph){Key(0x10,0);Key(0x57,0);Key(0x57,2);Key(0x10,2);}
                    else{Key(8,0);Key(8,2);}
                    int n=0;
                    for(;;){
                        int ink=Ink(win,b,g,roi);n++;
                        if(glyph?ink>=20:ink<=4)break;
                        if(t.ElapsedMilliseconds>=1500)throw new Exception("Expected glyph transition did not reach the screen");
                        Thread.Sleep(5);
                    }
                    result.Add(new Sample{Key=glyph?"W":"Backspace",Ms=t.Elapsed.TotalMilliseconds,Samples=n});
                    VerifyTarget(win);
                    Thread.Sleep(125);
                }
            }
            return result.ToArray();
        }finally{if(old!=IntPtr.Zero)SetThreadDpiAwarenessContext(old);}
    }
}
'@
}
ConvertTo-Json -Compress -InputObject @([RexFormLatency]::Measure($p.MainWindowHandle,$X,$Y,$Pairs))
