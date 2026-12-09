// Optional x64 WebView2 bridge. Rust owns the terminal; this STA owns the HWND,
// the live document and the WebView2 message pump. No debugging TCP endpoint.
using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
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
            if(!(args.Length==4 && (args[3]=="rgb" || args[3]=="damage" || args[3]=="async-png" || args[3]=="async-fast-png")))return 2;
            if(!Console.IsInputRedirected || !Console.IsOutputRedirected)return 2;
            // Releases carry the SDK DLLs beside the host; source builds use an absolute-path file.
            string native=AppDomain.CurrentDomain.BaseDirectory;
            string corePath=Path.Combine(native,"Microsoft.Web.WebView2.Core.dll");
            if(!File.Exists(corePath) || !File.Exists(Path.Combine(native,"WebView2Loader.dll"))){
                string[] paths=File.ReadAllLines(Path.Combine(native,"ttb-webview2.paths"));
                if(paths.Length!=2 || !Path.IsPathRooted(paths[0]) || !Path.IsPathRooted(paths[1])) return 2;
                corePath=paths[0];native=paths[1];
            }
            Assembly core=Assembly.LoadFrom(corePath);
            AppDomain.CurrentDomain.AssemblyResolve+=(s,e)=>e.Name==core.FullName?core:null;
            SetProcessDpiAwarenessContext(new IntPtr(-4));
            return Start(args,native);
        } catch(Exception e) {Console.Error.WriteLine("WebView2 startup: "+e.Message);return 1;}
    }
    [MethodImpl(MethodImplOptions.NoInlining)] static int Start(string[] args,string native) {
        CoreWebView2Environment.SetLoaderDllFolderPath(native);
        var size=new Size(int.Parse(args[1]),int.Parse(args[2]));
        if(size.Width<1||size.Height<1||size.Width>4096||size.Height>4096||(long)size.Width*size.Height>8294400)return 2;
        using(var host=new PageHost(args[0],size,args[3])){Application.Run(host);return host.Result;}
    }
}

internal sealed class PageHost:Form {
    readonly string root; readonly Size pixels; readonly bool rawRgb, damage, asyncPng;
    Task<Snapshot> pendingRefresh;
    ulong refreshNavigation;
    Size refreshSize;
    bool discardRefresh, awaitingContent;
    bool navigatingLocalFile, visitedLocalFile;
    FileNavigation fileNavigation;
    string navigationNotice;
    bool fastPng;
    const int MaxPng=40*1024*1024, MaxScreenshotJson=(MaxPng+2)/3*4+256;
    readonly JavaScriptSerializer screenshotJson=new JavaScriptSerializer(){MaxJsonLength=MaxScreenshotJson};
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
    int[] lastPixels, scratchPixels;
    Size lastSize;
    ulong lastNavigation;
    protected override bool ShowWithoutActivation {get{return true;}}
    public PageHost(string root,Size pixels,string format){
        this.root=root;this.pixels=pixels;rawRgb=format=="rgb";damage=format=="damage";
        asyncPng=!rawRgb && !damage;
        fastPng=damage || format=="async-fast-png";
        FormBorderStyle=FormBorderStyle.None;ShowInTaskbar=false;StartPosition=FormStartPosition.Manual;
        AutoScaleMode=AutoScaleMode.None;Location=new Point(-30000,-30000);ClientSize=pixels;
        Shown+=async delegate{await Loop();};
    }
    static bool AllowedHttp(string s){Uri u;return s!=null && s.Length<=4096 && Uri.TryCreate(s,UriKind.Absolute,out u) && (u.Scheme=="https"||u.Scheme=="http") && u.Host.Length!=0 && u.UserInfo.Length==0;}
    static readonly char[] FileUrlSuffix={'?','#'};
    static bool AsciiLetter(char c){return (c>='A' && c<='Z') || (c>='a' && c<='z');}
    static Uri LocalFileUri(string s){
        if(s==null || s.Length<=11 || s.Length>4096 || !s.StartsWith("file:///",StringComparison.OrdinalIgnoreCase)
            || !AsciiLetter(s[8]) || s[9]!=':' || s[10]!='/' || s[11]=='/' || s.Any(c=>c<=' ' || c>='\x7f' || c=='\\'))return null;
        int end=s.IndexOfAny(FileUrlSuffix,11);if(end<0)end=s.Length;
        if(end==11 || s[end-1]=='/')return null;
        for(int i=11;i<end;i++){
            char c=s[i];if(c=='/')continue;
            if(c=='%'){
                if(i+2>=end || !Uri.IsHexDigit(s[i+1]) || !Uri.IsHexDigit(s[i+2]))return null;
                c=(char)(16*Uri.FromHex(s[i+1])+Uri.FromHex(s[i+2]));i+=2;
            }
            // Do not let URL escapes introduce separators, alternate streams or control characters.
            if(c<' ' || c=='\x7f' || "\\/:\"*<>?|".IndexOf(c)>=0)return null;
        }
        // System.Uri can treat a file URL's query as part of the Windows path.
        // Use only the document path for validation; navigate with the full URL.
        Uri uri;
        if(!Uri.TryCreate(s.Substring(0,end),UriKind.Absolute,out uri) || !uri.IsFile || uri.IsUnc || uri.Host.Length!=0)return null;
        string path=uri.LocalPath;
        return path.Length>3 && AsciiLetter(path[0]) && path[1]==':' && path[2]=='\\' && path[path.Length-1]!='\\'?uri:null;
    }
    bool OnFilePage {get{return navigatingLocalFile && LocalFileUri(page.Source)!=null;}}
    sealed class FileNavigation {
        public readonly Uri Target;
        public readonly CoreWebView2NavigationKind Kind;
        public readonly TaskCompletionSource<bool> Started=new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        public FileNavigation(Uri target,CoreWebView2NavigationKind kind){Target=target;Kind=kind;}
    }
    bool AllowNavigation(CoreWebView2NavigationStartingEventArgs e){
        var permit=fileNavigation;fileNavigation=null; // Consume on the first top-level start, even on mismatch.
        Uri local=LocalFileUri(e.Uri);
        // WebView2 can report IsUserInitiated=false on GoBack even for the
        // host call (for example after a canceled page history traversal).
        bool explicitFile=local!=null && permit!=null && e.NavigationKind==permit.Kind
            && (e.IsUserInitiated || permit.Kind==CoreWebView2NavigationKind.BackOrForward)
            && String.Equals(local.AbsoluteUri,permit.Target.AbsoluteUri,StringComparison.Ordinal);
        bool allow=AllowedHttp(e.Uri) || (local!=null && !e.IsRedirected && (explicitFile || OnFilePage)
            && (explicitFile || File.Exists(local.LocalPath)));
        if(allow){navigatingLocalFile=local!=null;visitedLocalFile|=navigatingLocalFile;}
        if(permit!=null)permit.Started.TrySetResult(allow && explicitFile);
        return allow;
    }
    async Task Initialize(){
        var env=await CoreWebView2Environment.CreateAsync(null,Path.Combine(root,"profile"),null);
        controller=await env.CreateCoreWebView2ControllerAsync(Handle);
        controller.Bounds=new Rectangle(Point.Empty,pixels);controller.IsVisible=true;page=controller.CoreWebView2;
        page.Settings.AreHostObjectsAllowed=false;page.Settings.IsWebMessageEnabled=false;
        page.Settings.AreDevToolsEnabled=false;page.Settings.AreDefaultContextMenusEnabled=false;
        page.Settings.AreDefaultScriptDialogsEnabled=false;page.IsMuted=true;
        page.NavigationStarting+=(s,e)=>{
            navigation=e.NavigationId;editing=null;
            if(!AllowNavigation(e))e.Cancel=true;
            if(asyncPng){
                discardRefresh=true;awaitingContent=!e.Cancel;
                navigationNotice=e.Cancel?"Navigation blocked":null;
            }
        };
        if(asyncPng){
            page.SourceChanged+=(s,e)=>{
                // A hash or pushState change does not get a new navigation ID.
                discardRefresh=true;dirty=true;
            };
            page.ContentLoading+=(s,e)=>{
                if(e.NavigationId==navigation){awaitingContent=false;dirty=true;}
            };
        }
        if(!rawRgb)page.NavigationCompleted+=(s,e)=>{
            if(e.NavigationId!=navigation)return;
            dirty=true;awaitingContent=false;
            if(asyncPng && !e.IsSuccess && e.WebErrorStatus!=CoreWebView2WebErrorStatus.OperationCanceled)
                navigationNotice="Navigation failed: "+e.WebErrorStatus;
        };
        page.FrameNavigationStarting+=(s,e)=>{if(!AllowedHttp(e.Uri)&&e.Uri!="about:blank"&&e.Uri!="about:srcdoc")e.Cancel=true;};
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
    Task Navigate(Action action,bool deferred){
        if(!deferred)return ObserveNavigation(()=>{action();return Task.FromResult(0);},false);
        editing=null;action();return Task.FromResult(0);
    }
    async Task NavigateToFile(Uri target,CoreWebView2NavigationKind kind,Action action,bool deferred){
        var permit=new FileNavigation(target,kind);
        try{
            await Navigate(()=>{fileNavigation=permit;action();},deferred);
            // The deferred path only waits for the decision, not for content or a frame.
            if(deferred && (await Task.WhenAny(permit.Started.Task,Task.Delay(2000))!=permit.Started.Task || !await permit.Started.Task))
                throw new IOException("Local navigation did not start");
        }finally{if(fileNavigation==permit)fileNavigation=null;}
    }
    sealed class HistoryEntry {public string url {get;set;}}
    sealed class HistoryState {public int currentIndex {get;set;} public HistoryEntry[] entries {get;set;}}
    async Task TraverseHistory(bool back,bool deferred){
        Action traverse=back?(Action)page.GoBack:page.GoForward;
        if(visitedLocalFile && !OnFilePage){
            // A browser history command may cross from the web to a previously
            // opened file. Arm only the target of this host command, never a page's history script.
            string source=page.Source;
            var history=new JavaScriptSerializer().Deserialize<HistoryState>(await page.CallDevToolsProtocolMethodAsync("Page.getNavigationHistory","{}"));
            int index=history.currentIndex+(back?-1:1);
            if(page.Source==source && index>=0 && index<history.entries.Length){
                Uri local=LocalFileUri(history.entries[index].url);
                if(local!=null && File.Exists(local.LocalPath)){
                    await NavigateToFile(local,CoreWebView2NavigationKind.BackOrForward,traverse,deferred);return;
                }
            }
        }
        await Navigate(traverse,deferred);
    }
    async Task<bool> ObserveNavigation(Func<Task> action,bool optional,Func<Task<bool>> tryFocus=null){
        var done=new TaskCompletionSource<bool>();ulong? id=null;
        EventHandler<CoreWebView2NavigationStartingEventArgs> start=(s,e)=>{if(!id.HasValue)id=e.NavigationId;};
        EventHandler<CoreWebView2NavigationCompletedEventArgs> finish=(s,e)=>{if(id==e.NavigationId)done.TrySetResult(e.IsSuccess);};
        page.NavigationStarting+=start;page.NavigationCompleted+=finish;
        try{
            await action();
            if(optional && !id.HasValue){
                if(tryFocus!=null && await tryFocus() && !id.HasValue)return true;
                await Task.WhenAny(done.Task,Task.Delay(200));if(!id.HasValue)return false;
            }
            if(await Task.WhenAny(done.Task,Task.Delay(12000))!=done.Task){page.Stop();throw new TimeoutException();}
            if(!await done.Task)throw new IOException("Navigation failed");
            return false;
        }finally{page.NavigationStarting-=start;page.NavigationCompleted-=finish;}
    }
    const string ClickEdit="click-edit ", ClickFocus="click-focus ", FormText="form-text ", FormKey="form-key ", DeferScroll="defer-scroll ", DeferNav="defer-nav ";
    const string IsEditable="!!e&&!e.matches(':disabled')&&!e.readOnly&&(e.tagName==='TEXTAREA'||(e.tagName==='INPUT'&&['text','search','url','email','tel'].includes(e.type)))";
    const string Editable="(()=>{const e=document.activeElement;return "+IsEditable+"})()";
    bool EditActive {get{return editing==navigation;}}
    async Task<bool> BeginText(string probe=Editable){
        editing=null;
        ulong before=navigation;
        if(await page.ExecuteScriptAsync(probe)!="true" || before!=navigation) return false;
        editing=before;
        return true;
    }
    async Task<bool> CheckTextFocus(){
        if(EditActive && await page.ExecuteScriptAsync(Editable)=="true" && EditActive)return true;
        editing=null;
        return false;
    }
    async Task DispatchKey(string key,int vk,bool shift){
        var json=new JavaScriptSerializer();int modifiers=shift?8:0;
        string text=vk==13?"\r":"";
        await page.CallDevToolsProtocolMethodAsync("Input.dispatchKeyEvent",json.Serialize(new {
            type=vk==13?"keyDown":"rawKeyDown",key=key,code=key,windowsVirtualKeyCode=vk,modifiers=modifiers,text=text
        }));
        await page.CallDevToolsProtocolMethodAsync("Input.dispatchKeyEvent",json.Serialize(new {
            type="keyUp",key=key,code=key,windowsVirtualKeyCode=vk,modifiers=modifiers
        }));
    }
    async Task<string> EditForm(string cmd){
        if(!await CheckTextFocus())return "Field or page changed; input not sent";
        if(cmd.StartsWith(FormText,StringComparison.Ordinal)){
            string text=cmd.Substring(FormText.Length);
            if(text.Length==0||text.Length>1024||text.Any(c=>c<' '||c>'~'))throw new ArgumentException();
            // Text is JSON data for the browser input API, never JavaScript source.
            await page.CallDevToolsProtocolMethodAsync("Input.insertText",new JavaScriptSerializer().Serialize(new {text=text}));
        }else{
            string[] parts=cmd.Substring(FormKey.Length).Split(' ');int vk,count,shift;
            if(parts.Length!=3||!int.TryParse(parts[0],out vk)||!int.TryParse(parts[1],out count)||!int.TryParse(parts[2],out shift)
                ||count<1||count>64||shift<0||shift>1||((vk==9||vk==13)&&count!=1))throw new ArgumentException();
            string key;
            switch(vk){
                case 8:key="Backspace";break;
                case 9:key="Tab";break;
                case 13:key="Enter";break;
                case 35:key="End";break;
                case 36:key="Home";break;
                case 37:key="ArrowLeft";break;
                case 38:key="ArrowUp";break;
                case 39:key="ArrowRight";break;
                case 40:key="ArrowDown";break;
                case 46:key="Delete";break;
                default:throw new ArgumentException();
            }
            if(vk==13){
                if(asyncPng){discardRefresh=true;await DispatchKey(key,vk,shift==1);}
                else await ObserveNavigation(()=>DispatchKey(key,vk,shift==1),true);
            }else for(int i=0;i<count;i++){
                await DispatchKey(key,vk,shift==1);
                if(i+1<count && !await CheckTextFocus())break;
            }
        }
        await CheckTextFocus(); // Tab/Enter or a page handler may have moved focus.
        return null;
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
    async Task DispatchClick(PointF p){
        await DispatchMouse(new {type="mousePressed",x=p.X,y=p.Y,button="left",buttons=1,clickCount=1});
        await DispatchMouse(new {type="mouseReleased",x=p.X,y=p.Y,button="left",buttons=0,clickCount=1});
    }
    async Task<bool> PageClick(string args,bool editOnClick,bool fastFocus=false,bool deferred=false){
        var p=PagePoint(args.Split(' '),2);
        editing=null;
        ulong before=navigation;
        if(deferred){
            await DispatchClick(p);
            if(editOnClick && before==navigation && !awaitingContent)await BeginText();
            return false;
        }
        Func<Task<bool>> tryFocus=null;
        if(fastFocus){
            // Take the fast path only if the editable that got focus is the clicked element.
            // A button or link leaving an existing field focused still takes the normal path.
            string point=new JavaScriptSerializer().Serialize(new[]{p.X,p.Y});
            tryFocus=()=>BeginText("(()=>{const e=document.activeElement;return document.elementFromPoint(..."+point+")===e&&"+IsEditable+"})()");
        }
        bool focused=await ObserveNavigation(()=>DispatchClick(p),true,tryFocus);
        // Don't start editing on a new page, even if it autofocuses a field.
        if(!focused && editOnClick && before==navigation)await BeginText();
        return focused && EditActive;
    }
    async Task<string> Act(string cmd,bool deferred=false){
        bool editOnClick=cmd.StartsWith(ClickEdit,StringComparison.Ordinal);
        if(cmd.StartsWith("open ",StringComparison.Ordinal)){
            string uri=cmd.Substring(5);
            Uri local=LocalFileUri(uri);
            if(local!=null){
                if(!File.Exists(local.LocalPath))return "Local file not found or inaccessible";
                if(OnFilePage)await Navigate(()=>page.Navigate(uri),deferred);
                else await NavigateToFile(local,CoreWebView2NavigationKind.NewDocument,()=>page.Navigate(uri),deferred);
            }else if(AllowedHttp(uri))await Navigate(()=>page.Navigate(uri),deferred);
            else throw new ArgumentException();
        } else if(editOnClick || cmd.StartsWith("click ",StringComparison.Ordinal)){
            await PageClick(cmd.Substring(editOnClick?ClickEdit.Length:6),editOnClick,deferred:deferred);
        } else if(cmd.StartsWith("wheel ",StringComparison.Ordinal)){
            await Wheel(cmd.Substring(6));
        } else if(cmd.StartsWith("resize ",StringComparison.Ordinal)){
            var parts=cmd.Substring(7).Split('x'); int w,h;
            if(parts.Length!=2||!int.TryParse(parts[0],out w)||!int.TryParse(parts[1],out h)||w<1||h<1||w>4096||h>4096||(long)w*h>8294400)throw new ArgumentException();
            ClientSize=new Size(w,h);controller.Bounds=new Rectangle(Point.Empty,ClientSize);
        } else switch(cmd){
            case "back": if(!page.CanGoBack)return "No back history";await TraverseHistory(true,deferred);break;
            case "forward": if(!page.CanGoForward)return "No forward history";await TraverseHistory(false,deferred);break;
            case "reload":await Navigate(page.Reload,deferred);break;
            case "down":case "up":await page.ExecuteScriptAsync("window.scrollBy({top:"+(cmd=="down"?"1":"-1")+"*innerHeight*0.7,behavior:'instant'})");break;
            case "tab":case "shift-tab":case "tab-edit":case "shift-tab-edit":{
                ulong before=navigation;editing=null;
                await DispatchKey("Tab",9,cmd.StartsWith("shift-",StringComparison.Ordinal));
                if(before==navigation && cmd.EndsWith("-edit",StringComparison.Ordinal))await BeginText();
                break;
            }
            case "begin-text":
                return await BeginText()?null:"Tab to a plain text field first";
            case "end-text":
                bool wasEditing=EditActive;editing=null;
                if(wasEditing)await page.ExecuteScriptAsync("(()=>{const e=document.activeElement;if(e instanceof HTMLElement)e.blur()})()");
                break;
            case "next":
                // A keyboard-only link picker, not a synthetic click or arbitrary JS interface.
                string found=await page.ExecuteScriptAsync(@"(()=>{const a=Array.from(document.querySelectorAll('a[href]')).filter(x=>(/^https?:$/.test(x.protocol)"+(OnFilePage?"||x.protocol==='file:'":"")+@")&&x.getClientRects().length);if(!a.length)return false;const e=a[(a.indexOf(document.activeElement)+1)%a.length];e.focus();e.scrollIntoView({block:'nearest'});return true})()");
                if(found!="true")return "No selectable links";break;
            case "follow":
                string json=await page.ExecuteScriptAsync("(()=>{const e=document.activeElement;return e&&e.tagName==='A'?e.href.slice(0,4097):null})()");
                string href=new JavaScriptSerializer().Deserialize<string>(json);
                if(AllowedHttp(href))await Navigate(()=>page.Navigate(href),deferred);
                else if(LocalFileUri(href)!=null){
                    if(!OnFilePage)return "Local file links are blocked on web pages";
                    // Activate file links in the renderer, so the host does not
                    // elevate a page-controlled href into an explicit open command.
                    if(deferred)await DispatchKey("Enter",13,false);
                    else await ObserveNavigation(()=>DispatchKey("Enter",13,false),true);
                }
                else if(await page.ExecuteScriptAsync("document.activeElement.matches('button:not(:disabled),input[type=submit]:not(:disabled),input[type=button]:not(:disabled)')")=="true"){
                    if(deferred)await page.ExecuteScriptAsync("document.activeElement.click()");
                    else await ObserveNavigation(()=>page.ExecuteScriptAsync("document.activeElement.click()"),true);
                }
                else return "Select a link or button first";
                break;
            case "paint":break;
            default:throw new ArgumentException();
        }
        return null;
    }
    // Decode only our own bounded WebView2 snapshot, not PNGs from the shell or network.
    static byte[] CaptureRgb(MemoryStream png,Size size){
        png.Position=0;
        using(var image=Image.FromStream(png)){
            if(image.Size!=size)throw new IOException("WebView2 snapshot size mismatch");
            using(var bitmap=new Bitmap(size.Width,size.Height,PixelFormat.Format24bppRgb)){
                using(var g=Graphics.FromImage(bitmap)){g.Clear(Color.White);g.DrawImageUnscaled(image,0,0);}
                var bits=bitmap.LockBits(new Rectangle(Point.Empty,size),ImageLockMode.ReadOnly,PixelFormat.Format24bppRgb);
                try{
                    int row=size.Width*3;
                    byte[] rgb=new byte[row*size.Height];
                    for(int y=0;y<size.Height;y++)Marshal.Copy(IntPtr.Add(bits.Scan0,y*bits.Stride),rgb,y*row,row);
                    for(int i=0;i<rgb.Length;i+=3){byte blue=rgb[i];rgb[i]=rgb[i+2];rgb[i+2]=blue;}
                    return rgb;
                }finally{bitmap.UnlockBits(bits);}
            }
        }
    }
    static void ReadArgb(MemoryStream png,Size size,int[] pixels){
        png.Position=0;
        using(var bitmap=(Bitmap)Image.FromStream(png)){
            if(bitmap.Size!=size)throw new IOException("WebView2 snapshot size mismatch");
            var bits=bitmap.LockBits(new Rectangle(Point.Empty,size),ImageLockMode.ReadOnly,PixelFormat.Format32bppArgb);
            try{
                int w=size.Width;
                if(bits.Stride==w*4)Marshal.Copy(bits.Scan0,pixels,0,pixels.Length);
                else for(int y=0;y<size.Height;y++)Marshal.Copy(IntPtr.Add(bits.Scan0,y*bits.Stride),pixels,y*w,w);
            }finally{bitmap.UnlockBits(bits);}
        }
    }
    static Rectangle Changed(int[] old,int[] next,Size size){
        int w=size.Width,minX=w,minY=size.Height,maxX=-1,maxY=-1;
        for(int y=0,i=0;y<size.Height;y++)for(int x=0;x<w;x++,i++){
            if(old[i]==next[i])continue;
            minX=Math.Min(minX,x);maxX=Math.Max(maxX,x);minY=Math.Min(minY,y);maxY=y;
        }
        return maxX<0?Rectangle.Empty:Rectangle.FromLTRB(minX,minY,maxX+1,maxY+1);
    }
    static byte[] PatchRgba(int[] pixels,int width,Rectangle rect){
        var rgba=new byte[rect.Width*rect.Height*4];
        for(int y=rect.Top,i=0;y<rect.Bottom;y++)for(int x=rect.Left;x<rect.Right;x++){
            int argb=pixels[y*width+x];
            rgba[i++]=(byte)(argb>>16);rgba[i++]=(byte)(argb>>8);rgba[i++]=(byte)argb;rgba[i++]=(byte)(argb>>24);
        }
        return rgba;
    }
    // Header + UTF-8 status + full PNG or capture-pending (RBA1), size and
    // RGB (RBW8), or PNG/RGBA patch (RBW9). Patch metadata is canvas size
    // followed by x,y,w,h.
    void Send(string status,byte[] image,bool editable,bool notice,Size size=default(Size),Rectangle patch=default(Rectangle),bool pending=false){
        status=status??"";if(status.Length>1024)status=status.Substring(0,1024);
        byte[] text=Encoding.UTF8.GetBytes(status);
        bool delta=!patch.IsEmpty;
        int metadata=delta?24:rawRgb && image.Length!=0?8:0;
        using(var w=new BinaryWriter(stdout,Encoding.UTF8,true)){
            w.Write(damage?0x39574252u:rawRgb?0x38574252u:0x31414252u);w.Write(text.Length);w.Write(image.Length+metadata);
            w.Write((editable?1u:0u)|(notice?2u:0u)|(delta?4u:0u)|(pending?8u:0u));w.Write(text);
            if(metadata!=0){w.Write(size.Width);w.Write(size.Height);}
            if(delta){w.Write(patch.X);w.Write(patch.Y);w.Write(patch.Width);w.Write(patch.Height);}
            w.Write(image);w.Flush();
        }
    }
    void SendSnapshot(string status,MemoryStream png,Size size,bool refresh,bool notice){
        if(!damage){Send(status,rawRgb?CaptureRgb(png,size):png.ToArray(),EditActive,notice,size);return;}
        bool canPatch=refresh && lastPixels!=null && lastSize==size && lastNavigation==navigation;
        int count=size.Width*size.Height;
        if(scratchPixels==null || scratchPixels.Length!=count)scratchPixels=new int[count];
        ReadArgb(png,size,scratchPixels);
        var rect=canPatch?Changed(lastPixels,scratchPixels,size):Rectangle.Empty;
        int area=rect.Width*rect.Height;
        if(canPatch && rect.IsEmpty)Send("",Empty,EditActive,false);
        // Compare with the *compressed* PNG, not the raw viewport. Allow for extra APC metadata.
        else if(canPatch && area<=count/4 && area*4+128<png.Length)
            Send(status,PatchRgba(scratchPixels,size.Width,rect),EditActive,notice,size,rect);
        else Send(status,png.ToArray(),EditActive,notice,size);
        var previous=lastPixels;lastPixels=scratchPixels;scratchPixels=previous;
        lastSize=size;lastNavigation=navigation;
    }
    sealed class DevToolsPng {public string data {get;set;}}
    static int BigEndian(byte[] b,int i){return (b[i]<<24)|(b[i+1]<<16)|(b[i+2]<<8)|b[i+3];}
    static void ObserveLateFault(Task task){task.ContinueWith(t=>t.Exception,TaskContinuationOptions.OnlyOnFaulted);}
    async Task<MemoryStream> CapturePng(Size size,bool refresh){
        // Try faster lossless encoding for damage or the opt-in full PNG mode.
        // Explicit redraws and Sixel keep the existing snapshot API.
        if(refresh && fastPng){
            try{
                var pending=page.CallDevToolsProtocolMethodAsync("Page.captureScreenshot",
                    "{\"format\":\"png\",\"optimizeForSpeed\":true,\"fromSurface\":true,\"captureBeyondViewport\":false}");
                if(await Task.WhenAny(pending,Task.Delay(750))!=pending){
                    // The CDP request isn't cancellable; ignore any late answer.
                    ObserveLateFault(pending);
                    throw new TimeoutException();
                }
                string response=await pending;
                if(String.IsNullOrEmpty(response)||response.Length>MaxScreenshotJson)throw new IOException();
                var snapshot=screenshotJson.Deserialize<DevToolsPng>(response);
                if(snapshot==null||String.IsNullOrEmpty(snapshot.data))throw new IOException();
                byte[] bytes=Convert.FromBase64String(snapshot.data);
                if(bytes.Length<24||bytes.Length>MaxPng||BigEndian(bytes,0)!=unchecked((int)0x89504E47u)
                    ||BigEndian(bytes,4)!=0x0D0A1A0A||BigEndian(bytes,8)!=13||BigEndian(bytes,12)!=0x49484452
                    ||BigEndian(bytes,16)!=size.Width||BigEndian(bytes,20)!=size.Height)throw new IOException();
                return new MemoryStream(bytes,false);
            }catch(Exception e){
                if(!(e is IOException||e is InvalidOperationException||e is ArgumentException||e is FormatException||e is COMException||e is TimeoutException))throw;
                fastPng=false;
                Console.Error.WriteLine("WebView2 fast PNG unavailable ("+e.GetType().Name+"); using CapturePreviewAsync");
            }
        }
        var png=new MemoryStream();
        try{await page.CapturePreviewAsync(CoreWebView2CapturePreviewImageFormat.Png,png);return png;}
        catch{png.Dispose();throw;}
    }
    sealed class Snapshot {
        public readonly byte[] Image,Digest;
        public Snapshot(MemoryStream png){
            if(png.Length==0||png.Length>MaxPng)throw new IOException();
            png.Position=0;
            using(var sha=SHA256.Create()){Digest=sha.ComputeHash(png);}
            Image=png.ToArray();
        }
    }
    async Task<Snapshot> CaptureRefresh(Size size){
        // All WebView2 calls stay on the STA. Hash/copy only our own buffer off it.
        using(var png=await CapturePng(size,true))return await Task.Run(()=>new Snapshot(png));
    }
    void StartRefresh(){
        // The client can issue input requests while this task runs, but only a
        // poll can pull the image over the pipe; its bytes cannot precede an input reply.
        refreshNavigation=navigation;refreshSize=controller.Bounds.Size;discardRefresh=false;
        pendingRefresh=CaptureRefresh(refreshSize);
        Send("",Empty,EditActive,false,pending:true);
    }
    void PollRefresh(){
        var task=pendingRefresh;
        if(task==null||!task.IsCompleted){Send("",Empty,EditActive,false,pending:task!=null);return;}
        pendingRefresh=null;
        if(discardRefresh||refreshNavigation!=navigation||refreshSize!=controller.Bounds.Size){
            ObserveLateFault(task);dirty=true;Send("",Empty,EditActive,false);return;
        }
        var frame=task.GetAwaiter().GetResult();
        if(lastDigest!=null && frame.Digest.SequenceEqual(lastDigest)){Send("",Empty,EditActive,false);return;}
        Send(page.Source,frame.Image,EditActive,false);
        lastDigest=frame.Digest;
    }
    async Task DrainRefresh(){
        var task=pendingRefresh;
        if(task==null)return;
        pendingRefresh=null;
        // An explicit redraw supersedes the old result, but cannot start a
        // second capture until WebView2 returns from the first one.
        try{await task;}catch{ /* The discarded task can fail without affecting the redraw. */ }
    }
    async Task Loop(){
        try{
            await Initialize();
            bool inputPending=false;
            for(;;){
                string cmd=await Task.Run(()=>Console.ReadLine()); // stdin is the private Rust pipe
                if(cmd==null||cmd=="quit")break;
                try {
                    if(asyncPng && cmd=="poll-refresh"){PollRefresh();continue;}
                    if(asyncPng && cmd.StartsWith(DeferNav,StringComparison.Ordinal)){
                        string action=cmd.Substring(DeferNav.Length);
                        if(action!="back" && action!="forward" && action!="reload" && action!="follow"
                            && !action.StartsWith("open ",StringComparison.Ordinal) && !action.StartsWith("click ",StringComparison.Ordinal)
                            && !action.StartsWith(ClickEdit,StringComparison.Ordinal))throw new ArgumentException();
                        discardRefresh=true;navigationNotice=null;
                        string navNote=await Act(action,true);
                        inputPending|=navNote==null;
                        Send(navNote??"",Empty,EditActive,navNote!=null);continue;
                    }
                    if(cmd.StartsWith(FormText,StringComparison.Ordinal)||cmd.StartsWith(FormKey,StringComparison.Ordinal)){
                        string editNote=await EditForm(cmd);
                        // Don't capture a full viewport for each keystroke. The
                        // next refresh coalesces paints from a burst of input.
                        if(editNote==null)inputPending=true;
                        Send(editNote??page.Source,Empty,EditActive,editNote!=null);continue;
                    }
                    if(!rawRgb && cmd.StartsWith(DeferScroll,StringComparison.Ordinal)){
                        string scroll=cmd.Substring(DeferScroll.Length);
                        if(scroll!="up" && scroll!="down" && !scroll.StartsWith("wheel ",StringComparison.Ordinal))throw new ArgumentException();
                        await Act(scroll);
                        // Return after dispatch: no settle sleep or snapshot on the input path.
                        Send("",Empty,EditActive,false);continue;
                    }
                    bool scrollRefresh=!rawRgb && cmd=="refresh-scroll";
                    bool refresh=cmd=="refresh" || scrollRefresh;
                    string note=null;
                    if(refresh){
                        // During a scroll burst the Rust clock requests bounded samples even
                        // when compositor movement doesn't emit a LayerTree paint notification.
                        if(asyncPng && pendingRefresh!=null){Send("",Empty,EditActive,false,pending:true);continue;}
                        if(navigationNotice!=null){
                            Send(navigationNotice,Empty,EditActive,true);navigationNotice=null;continue;
                        }
                        bool due=scrollRefresh || inputPending || ((watching || asyncPng) && dirty)
                            || (!watching && sinceCapture.ElapsedMilliseconds>=1000);
                        // CapturePreview can still refer to the previous document before ContentLoading.
                        if(awaitingContent || !due){Send("",Empty,EditActive,false);continue;}
                    }else{
                        discardRefresh=true;
                        if(!rawRgb && cmd.StartsWith(ClickFocus,StringComparison.Ordinal)){
                            if(await PageClick(cmd.Substring(ClickFocus.Length),true,true)){
                                // Keep the existing page and let the next refresh capture focus and any typing.
                                inputPending=true;
                                Send("",Empty,true,false);continue;
                            }
                        }else{
                            // CDP validates the captured dimensions. Resizing a surface
                            // with a request in flight could falsely disable fast PNG.
                            if(asyncPng && cmd.StartsWith("resize ",StringComparison.Ordinal))await DrainRefresh();
                            note=await Act(cmd);
                        }
                        await Task.Delay(75); // snapshot, not a paint fence
                        if(asyncPng)await DrainRefresh();
                    }
                    // Clear BEFORE awaiting: a paint received during capture must survive.
                    dirty=false;inputPending=false;sinceCapture.Restart();
                    if(asyncPng && refresh){StartRefresh();continue;}
                    ulong before=navigation;
                    Size size=controller.Bounds.Size;
                    using(var png=await CapturePng(size,refresh)){
                        if(png.Length==0||png.Length>MaxPng)throw new IOException();
                        png.Position=0;
                        byte[] digest;using(var sha=SHA256.Create()){digest=sha.ComputeHash(png);}
                        if(refresh && lastDigest!=null && digest.SequenceEqual(lastDigest)){Send("",Empty,EditActive,false);continue;}
                        SendSnapshot(note??page.Source,png,size,refresh && before==navigation,note!=null);
                        lastDigest=digest;
                    }
                }catch(Exception e){dirty=true;discardRefresh=true;navigationNotice=null;editing=null;lastPixels=null;lastDigest=null;Send("Operation failed: "+e.GetType().Name,Empty,false,true);}
            }
            Result=0;
        }catch(Exception e){Console.Error.WriteLine("WebView2 host: "+e.GetType().Name+" (0x"+e.HResult.ToString("X8")+")");}
        finally{
            if(pendingRefresh!=null)ObserveLateFault(pendingRefresh);
            try{if(controller!=null)controller.Close();}finally{Close();}
        }
    }
}
