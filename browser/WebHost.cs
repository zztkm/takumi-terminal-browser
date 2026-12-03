// Optional x64 WebView2 bridge. Rust owns the terminal; this STA owns the HWND,
// the live document and the WebView2 message pump. No debugging TCP endpoint.
using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Security.Cryptography;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;
using System.Windows.Forms;
using System.Web.Script.Serialization;
using Microsoft.Web.WebView2.Core;

internal static class WebHost {
    [DllImport("user32")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [STAThread] static int Main(string[] args) {
        try {
            if(args.Length!=3 || !Console.IsInputRedirected || !Console.IsOutputRedirected) return 2;
            string[] paths=File.ReadAllLines(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"webview2.paths"));
            if(paths.Length!=2 || !Path.IsPathRooted(paths[0]) || !Path.IsPathRooted(paths[1])) return 2;
            Assembly core=Assembly.LoadFrom(paths[0]);
            AppDomain.CurrentDomain.AssemblyResolve+=(s,e)=>e.Name==core.FullName?core:null;
            SetProcessDpiAwarenessContext(new IntPtr(-4));
            return Start(args,paths[1]);
        } catch(Exception e) {Console.Error.WriteLine("WebView2 startup: "+e.Message);return 1;}
    }
    [MethodImpl(MethodImplOptions.NoInlining)] static int Start(string[] args,string native) {
        CoreWebView2Environment.SetLoaderDllFolderPath(native);
        var size=new Size(int.Parse(args[1]),int.Parse(args[2]));
        if(size.Width<1||size.Height<1||size.Width>4096||size.Height>4096||(long)size.Width*size.Height>8294400)return 2;
        using(var host=new PageHost(args[0],size)){Application.Run(host);return host.Result;}
    }
}

internal sealed class PageHost:Form {
    readonly string root; readonly Size pixels;
    readonly Stream stdout=Console.OpenStandardOutput();
    CoreWebView2Controller controller; CoreWebView2 page;
    public int Result=1;
    ulong navigation; ulong? editing;
    // The event callbacks and command loop run on the same STA. Coalesce changes
    // here, never queue a frame per notification or write unsolicited pipe data.
    CoreWebView2DevToolsProtocolEventReceiver paints,layers;
    bool dirty=true,watching;
    static readonly byte[] Empty=new byte[0];
    readonly Stopwatch sinceCapture=Stopwatch.StartNew();
    byte[] lastDigest;
    protected override bool ShowWithoutActivation {get{return true;}}
    public PageHost(string root,Size pixels){
        this.root=root;this.pixels=pixels;
        FormBorderStyle=FormBorderStyle.None;ShowInTaskbar=false;StartPosition=FormStartPosition.Manual;
        AutoScaleMode=AutoScaleMode.None;Location=new Point(-30000,-30000);ClientSize=pixels;
        Shown+=async delegate{await Loop();};
    }
    static bool Allowed(string s){Uri u;return s!=null && s.Length<=4096 && Uri.TryCreate(s,UriKind.Absolute,out u) && (u.Scheme=="https"||u.Scheme=="http") && u.Host.Length!=0 && u.UserInfo.Length==0;}
    async Task Initialize(){
        var env=await CoreWebView2Environment.CreateAsync(null,Path.Combine(root,"profile"),null);
        controller=await env.CreateCoreWebView2ControllerAsync(Handle);
        controller.Bounds=new Rectangle(Point.Empty,pixels);controller.IsVisible=true;page=controller.CoreWebView2;
        page.Settings.AreHostObjectsAllowed=false;page.Settings.IsWebMessageEnabled=false;
        page.Settings.AreDevToolsEnabled=false;page.Settings.AreDefaultContextMenusEnabled=false;
        page.Settings.AreDefaultScriptDialogsEnabled=false;page.IsMuted=true;
        page.NavigationStarting+=(s,e)=>{navigation=e.NavigationId;editing=null;if(!Allowed(e.Uri))e.Cancel=true;};
        page.FrameNavigationStarting+=(s,e)=>{if(!Allowed(e.Uri)&&e.Uri!="about:blank"&&e.Uri!="about:srcdoc")e.Cancel=true;};
        page.LaunchingExternalUriScheme+=(s,e)=>{e.Cancel=true;};
        page.PermissionRequested+=(s,e)=>{e.State=CoreWebView2PermissionState.Deny;};
        page.BasicAuthenticationRequested+=(s,e)=>{e.Cancel=true;};
        page.NewWindowRequested+=(s,e)=>{e.Handled=true;};
        page.DownloadStarting+=(s,e)=>{e.Cancel=true;e.Handled=true;};
        page.ServerCertificateErrorDetected+=(s,e)=>{e.Action=CoreWebView2ServerCertificateErrorAction.Cancel;};
        page.SetVirtualHostNameToFolderMapping("rex-browser.invalid",Path.Combine(root,"home"),CoreWebView2HostResourceAccessKind.Deny);
        try{
            paints=page.GetDevToolsProtocolEventReceiver("LayerTree.layerPainted");
            layers=page.GetDevToolsProtocolEventReceiver("LayerTree.layerTreeDidChange");
            paints.DevToolsProtocolEventReceived+=(s,e)=>{dirty=true;};
            layers.DevToolsProtocolEventReceived+=(s,e)=>{dirty=true;};
            await page.CallDevToolsProtocolMethodAsync("LayerTree.enable","{}");
            watching=true;
        }catch(Exception e){Console.Error.WriteLine("WebView2 paint notifications unavailable ("+e.GetType().Name+"); sampling once per second");}
    }
    // Start observing before issuing the request. Redirects retain the same navigation ID.
    Task Navigate(Action action){return ObserveNavigation(()=>{action();return Task.FromResult(0);},false);}
    async Task ObserveNavigation(Func<Task> action,bool optional){
        var done=new TaskCompletionSource<bool>();ulong? id=null;
        EventHandler<CoreWebView2NavigationStartingEventArgs> start=(s,e)=>{if(!id.HasValue)id=e.NavigationId;};
        EventHandler<CoreWebView2NavigationCompletedEventArgs> finish=(s,e)=>{if(id==e.NavigationId)done.TrySetResult(e.IsSuccess);};
        page.NavigationStarting+=start;page.NavigationCompleted+=finish;
        try{await action();if(optional && !id.HasValue){await Task.WhenAny(done.Task,Task.Delay(200));if(!id.HasValue)return;}
            if(await Task.WhenAny(done.Task,Task.Delay(12000))!=done.Task){page.Stop();throw new TimeoutException();}
            if(!await done.Task)throw new IOException("Navigation failed");
        }finally{page.NavigationStarting-=start;page.NavigationCompleted-=finish;}
    }
    const string Editable="(()=>{const e=document.activeElement;return !!e&&!e.disabled&&!e.readOnly&&(e.tagName==='TEXTAREA'||(e.tagName==='INPUT'&&['text','search','url','email','tel'].includes(e.type)))})()";
    async Task Tab(){
        await page.CallDevToolsProtocolMethodAsync("Input.dispatchKeyEvent","{\"type\":\"rawKeyDown\",\"key\":\"Tab\",\"code\":\"Tab\",\"windowsVirtualKeyCode\":9}");
        await page.CallDevToolsProtocolMethodAsync("Input.dispatchKeyEvent","{\"type\":\"keyUp\",\"key\":\"Tab\",\"code\":\"Tab\",\"windowsVirtualKeyCode\":9}");
    }
    PointF PagePoint(string[] parts,int count){
        int x,y;
        if(parts.Length!=count||!int.TryParse(parts[0],out x)||!int.TryParse(parts[1],out y)
            ||x<0||y<0||x>=controller.Bounds.Width||y>=controller.Bounds.Height)throw new ArgumentException();
        // The PNG and controller bounds use physical pixels; CDP hit tests in CSS pixels.
        double scale=controller.RasterizationScale*controller.ZoomFactor;
        return new PointF((float)(x/scale),(float)(y/scale));
    }
    Task DispatchMouse(object input){
        return page.CallDevToolsProtocolMethodAsync("Input.dispatchMouseEvent",new JavaScriptSerializer().Serialize(input));
    }
    async Task Wheel(string args){
        string[] parts=args.Split(' ');var p=PagePoint(parts,3);int dy;
        if(!int.TryParse(parts[2],out dy)||dy < -3840||dy>3840)throw new ArgumentException();
        await DispatchMouse(new {type="mouseWheel",x=p.X,y=p.Y,deltaX=0,deltaY=dy});
    }
    async Task PageClick(string args){
        var p=PagePoint(args.Split(' '),2);
        await ObserveNavigation(async ()=>{
            await DispatchMouse(new {type="mousePressed",x=p.X,y=p.Y,button="left",buttons=1,clickCount=1});
            await DispatchMouse(new {type="mouseReleased",x=p.X,y=p.Y,button="left",buttons=0,clickCount=1});
        },true);
    }
    async Task<string> Act(string cmd){
        if(cmd.StartsWith("open ",StringComparison.Ordinal)){
            string uri=cmd.Substring(5);if(!Allowed(uri))throw new ArgumentException();await Navigate(()=>page.Navigate(uri));
        } else if(cmd.StartsWith("click ",StringComparison.Ordinal)){
            await PageClick(cmd.Substring(6));
        } else if(cmd.StartsWith("wheel ",StringComparison.Ordinal)){
            await Wheel(cmd.Substring(6));
        } else if(cmd.StartsWith("insert ",StringComparison.Ordinal)){
            bool same=editing.HasValue && editing.Value==navigation;editing=null;
            if(!same || await page.ExecuteScriptAsync(Editable)!="true")return "Field or page changed; text not sent";
            string value=cmd.Substring(7);if(value.Length>1024)throw new ArgumentException();
            // Browser input API, not a script interpolated from what the user typed.
            await page.CallDevToolsProtocolMethodAsync("Input.insertText",new JavaScriptSerializer().Serialize(new {text=value}));
        } else if(cmd.StartsWith("resize ",StringComparison.Ordinal)){
            var parts=cmd.Substring(7).Split('x'); int w,h;
            if(parts.Length!=2||!int.TryParse(parts[0],out w)||!int.TryParse(parts[1],out h)||w<1||h<1||w>4096||h>4096||(long)w*h>8294400)throw new ArgumentException();
            ClientSize=new Size(w,h);controller.Bounds=new Rectangle(Point.Empty,ClientSize);
        } else switch(cmd){
            case "back": if(!page.CanGoBack)return "No back history";await Navigate(page.GoBack);break;
            case "forward": if(!page.CanGoForward)return "No forward history";await Navigate(page.GoForward);break;
            case "reload":await Navigate(page.Reload);break;
            case "down":case "up":await page.ExecuteScriptAsync("window.scrollBy({top:"+(cmd=="down"?"1":"-1")+"*innerHeight*0.7,behavior:'instant'})");break;
            case "tab":await Tab();break;
            case "begin-text":
                editing=null;
                if(await page.ExecuteScriptAsync(Editable)!="true")return "Tab to a plain text field first";
                editing=navigation;return "Insert: ";
            case "next":
                // A keyboard-only link picker, not a synthetic click or arbitrary JS interface.
                string found=await page.ExecuteScriptAsync(@"(()=>{const a=Array.from(document.querySelectorAll('a[href]')).filter(x=>/^https?:$/.test(x.protocol)&&x.getClientRects().length);if(!a.length)return false;const e=a[(a.indexOf(document.activeElement)+1)%a.length];e.focus();e.scrollIntoView({block:'nearest'});return true})()");
                if(found!="true")return "No selectable links";break;
            case "follow":
                string json=await page.ExecuteScriptAsync("(()=>{const e=document.activeElement;return e&&e.tagName==='A'?e.href.slice(0,4097):null})()");
                string href=new JavaScriptSerializer().Deserialize<string>(json);
                if(Allowed(href))await Navigate(()=>page.Navigate(href));
                else if(await page.ExecuteScriptAsync("document.activeElement.matches('button:not(:disabled),input[type=submit]:not(:disabled),input[type=button]:not(:disabled)')")=="true")
                    await ObserveNavigation(()=>page.ExecuteScriptAsync("document.activeElement.click()"),true);
                else return "Select a link or button first";
                break;
            case "paint":break;
            default:throw new ArgumentException();
        }
        return null;
    }
    // Fixed little-endian header + bounded UTF-8 status + PNG. Never print web
    // content, logs, base64 or diagnostic text to the binary protocol stream.
    void Send(string status,byte[] png,bool editable,bool notice){
        status=status??"";if(status.Length>1024)status=status.Substring(0,1024);
        byte[] text=Encoding.UTF8.GetBytes(status);
        using(var w=new BinaryWriter(stdout,Encoding.UTF8,true)){w.Write(0x33574252u);w.Write(text.Length);w.Write(png.Length);w.Write((editable?1u:0u)|(notice?2u:0u));w.Write(text);w.Write(png);w.Flush();}
    }
    async Task Loop(){
        try{
            await Initialize();
            for(;;){
                string cmd=await Task.Run(()=>Console.ReadLine()); // stdin is the private Rust pipe
                if(cmd==null||cmd=="quit")break;
                try {
                    bool refresh=cmd=="refresh";
                    string note=null;
                    if(refresh){
                        bool due=watching ? dirty : sinceCapture.ElapsedMilliseconds>=1000;
                        if(!due){Send("",Empty,false,false);continue;}
                    }else{
                        note=await Act(cmd);await Task.Delay(75); // snapshot, not a paint fence
                    }
                    // Clear BEFORE awaiting: a paint received during capture must survive.
                    dirty=false;sinceCapture.Restart();
                    using(var png=new MemoryStream()){
                        await page.CapturePreviewAsync(CoreWebView2CapturePreviewImageFormat.Png,png);
                        if(png.Length==0||png.Length>40*1024*1024)throw new IOException();
                        png.Position=0;
                        byte[] digest;using(var sha=SHA256.Create()){digest=sha.ComputeHash(png);}
                        if(refresh && lastDigest!=null && digest.SequenceEqual(lastDigest)){Send("",Empty,false,false);continue;}
                        Send(note??page.Source,png.ToArray(),cmd=="begin-text" && editing.HasValue,note!=null);
                        lastDigest=digest;
                    }
                }catch(Exception e){dirty=true;Send("Operation failed: "+e.GetType().Name,Empty,false,true);}
            }
            Result=0;
        }catch(Exception e){Console.Error.WriteLine("WebView2 host: "+e.GetType().Name+" (0x"+e.HResult.ToString("X8")+")");}
        finally{try{if(controller!=null)controller.Close();}finally{Close();}}
    }
}
