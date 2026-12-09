// A browser-owned raster, never part of the page DOM. Geometry follows the
// compact toolbar, icon buttons and inline tab strip of zenbu-labs/terminal-browser.
using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;

internal static class Toolbar {
    internal sealed class Site {
        public string Url,Title;
        public Image Icon; // borrowed for this synchronous draw on the STA
    }
    static readonly Color Paper=Color.FromArgb(250,250,250), Ink=Color.FromArgb(31,35,40),
        Muted=Color.FromArgb(105,111,118), Raised=Color.FromArgb(232,235,238);

    // The Rust hit map supplies ordered, exclusive column ends, not arbitrary
    // drawing commands. Scale those exact boundaries into screenshot pixels.
    internal static Bitmap Paint(Size size,int cols,string slots,int caret,bool selected,string draft,
        Site active,Func<uint,Site> other) {
        if(cols<10 || cols>size.Width || size.Width%cols!=0 || size.Height<1 || size.Height>4096 ||
            (long)size.Width*size.Height>8294400 || draft.Length>4096 || caret < -1 || caret>draft.Length)
            throw new ArgumentException();
        int bar=size.Height-size.Height/10; // transparent space before the first page pixel
        float rem=bar/2.1f, cy=bar/2f;
        var bitmap=new Bitmap(size.Width,size.Height,PixelFormat.Format32bppArgb);
        try {
            using(var g=Graphics.FromImage(bitmap)) using(var paper=new SolidBrush(Paper))
            using(var ink=new SolidBrush(Ink)) using(var muted=new SolidBrush(Muted))
            using(var raised=new SolidBrush(Raised)) using(var pen=new Pen(Muted,Math.Max(1f,rem*.095f)))
            using(var font=new Font("Consolas",Math.Max(1f,rem*.82f),FontStyle.Regular,GraphicsUnit.Pixel))
            using(var fmt=(StringFormat)StringFormat.GenericTypographic.Clone()) {
                g.Clear(Color.Transparent);g.PageUnit=GraphicsUnit.Pixel;
                g.FillRectangle(paper,0,0,size.Width,bar);
                g.SmoothingMode=SmoothingMode.AntiAlias;
                g.TextRenderingHint=TextRenderingHint.AntiAliasGridFit;
                pen.StartCap=pen.EndCap=LineCap.Round;pen.LineJoin=LineJoin.Round;
                fmt.FormatFlags|=StringFormatFlags.NoWrap|StringFormatFlags.MeasureTrailingSpaces;
                fmt.LineAlignment=StringAlignment.Center;fmt.Trimming=StringTrimming.EllipsisCharacter;
                var fields=slots.Split(',');if(fields.Length>37)throw new ArgumentException();
                bool multi=slots.Contains("x:");int first=0;
                foreach(string field in fields){
                    var pair=field.Split(':');int end;
                    if(pair.Length!=2||!int.TryParse(pair[1],out end)||end<=first||end>cols)throw new ArgumentException();
                    var rect=new RectangleF(first*(size.Width/cols),0,(end-first)*(size.Width/cols),bar);
                    var state=g.Save();g.SetClip(rect);
                    float cx=rect.Left+rect.Width/2, radius=Math.Min(rem*.30f,rect.Width*.3f);
                    string role=pair[0];
                    if(role=="a" && caret>=0){
                        var box=RectangleF.Inflate(rect,-Math.Min(rem*.12f,rect.Width*.05f),-bar*.13f);
                        using(var shape=Round(box,rem*.3f)) using(var fill=new SolidBrush(Color.White))
                        using(var edge=new Pen(Color.FromArgb(160,174,190),1f)){g.FillPath(fill,shape);g.DrawPath(edge,shape);}
                        Editor(g,box,font,fmt,ink,draft,caret,selected,rem);
                    } else if(role=="a" || role.StartsWith("s",StringComparison.Ordinal)) {
                        Site site=active;
                        if(role!="a"){uint id;if(!uint.TryParse(role.Substring(1),out id))throw new ArgumentException();site=other(id);}
                        if(multi && role=="a")g.FillRectangle(raised,rect.Left,bar*.15f,rect.Width,bar*.7f);
                        string label=DisplayUrl(site.Url);
                        if(multi && role!="a" && !String.IsNullOrEmpty(site.Title))label=site.Title;
                        Label(g,rect,font,fmt,role=="a"?ink:muted,pen,label,site.Icon,rem);
                    } else if(role=="x") {
                        g.FillRectangle(raised,rect.Left,bar*.15f,rect.Width,bar*.7f);
                        float r=radius*.65f;g.DrawLine(pen,cx-r,cy-r,cx+r,cy+r);g.DrawLine(pen,cx+r,cy-r,cx-r,cy+r);
                    } else if(role=="n"){
                        g.DrawLine(pen,cx-radius,cy,cx+radius,cy);g.DrawLine(pen,cx,cy-radius,cx,cy+radius);
                    } else if(role=="r"){
                        g.DrawArc(pen,cx-radius,cy-radius,2*radius,2*radius,6,305);
                        float x=cx+radius*.74f,y=cy-radius*.57f;
                        g.DrawLines(pen,new[]{new PointF(x,y-radius*.65f),new PointF(x,y),new PointF(x-radius*.65f,y)});
                    } else if(role=="p" || role=="f"){
                        float dx=role=="p"?-radius:radius;
                        g.DrawLines(pen,new[]{new PointF(cx-dx/2,cy-radius),new PointF(cx+dx/2,cy),new PointF(cx-dx/2,cy+radius)});
                    } else throw new ArgumentException();
                    g.Restore(state);first=end;
                }
                if(first!=cols)throw new ArgumentException();
            }
            return bitmap;
        } catch {bitmap.Dispose();throw;}
    }
    static string DisplayUrl(string url){
        // Keep non-HTTPS schemes visible. Editing always receives the actual Source.
        return url.StartsWith("https://",StringComparison.OrdinalIgnoreCase)?url.Substring(8):url;
    }
    static void Label(Graphics g,RectangleF rect,Font font,StringFormat fmt,Brush text,Pen pen,string label,Image icon,float rem){
        // Center icon + gap + measured text as ONE group, not just the text.
        if(label.Length>4096)label=label.Substring(0,4096);
        float available=Math.Max(1,rect.Width-Math.Min(rect.Width*.12f,rem*.7f)*2);
        float side=available>=rem*2?rem*.85f:0,gap=side>0?rem*.35f:0;
        float w=Math.Min(Math.Max(0,available-side-gap),Measure(g,font,fmt,label));
        float x=rect.Left+(rect.Width-w-side-gap)/2,cy=rect.Height/2;
        if(side>0){
            var dst=new RectangleF(x,cy-side/2,side,side);
            if(icon!=null)g.DrawImage(icon,dst);
            else { // Same-size neutral site glyph for offline pages and missing favicons.
                using(var thin=new Pen(pen.Color,Math.Max(1,rem*.06f))){
                    g.DrawEllipse(thin,dst);g.DrawEllipse(thin,x+side*.29f,dst.Y,side*.42f,side);
                    g.DrawLine(thin,x,cy,x+side,cy);
                }
            }
        }
        if(w>0)g.DrawString(label,font,text,new RectangleF(x+side+gap,0,w+.5f,rect.Height),fmt);
    }
    static float Measure(Graphics g,Font font,StringFormat fmt,string text){
        return text.Length==0?0:g.MeasureString(text,font,PointF.Empty,fmt).Width;
    }
    static void Editor(Graphics g,RectangleF box,Font font,StringFormat fmt,Brush ink,string draft,int caret,bool selected,float rem){
        box.Inflate(-Math.Min(rem*.45f,box.Width*.1f),0);g.SetClip(box,CombineMode.Intersect);
        float cw=Math.Max(1,Measure(g,font,fmt,"M"));int fit=Math.Max(1,(int)(box.Width/cw)-1);
        int start=Math.Max(0,caret-fit);string visible=draft.Substring(start,Math.Min(draft.Length-start,fit+1));
        float w=Measure(g,font,fmt,visible),h=font.GetHeight(g);
        if(selected && w>0){using(var selection=new SolidBrush(Color.FromArgb(190,217,249)))g.FillRectangle(selection,box.Left,box.Top+(box.Height-h)/2,w,h);}
        g.DrawString(visible,font,ink,new RectangleF(box.Left,box.Top,Math.Max(box.Width,w+1),box.Height),fmt);
        if(!selected){float x=box.Left+Measure(g,font,fmt,draft.Substring(start,caret-start));
            using(var p=new Pen(Ink,1f))g.DrawLine(p,x,box.Top+(box.Height-h)/2,x,box.Top+(box.Height+h)/2);}
    }
    static GraphicsPath Round(RectangleF b,float radius){
        float d=Math.Max(.1f,Math.Min(2*radius,Math.Min(b.Width,b.Height)));var path=new GraphicsPath();
        path.AddArc(b.Left,b.Top,d,d,180,90);path.AddArc(b.Right-d,b.Top,d,d,270,90);
        path.AddArc(b.Right-d,b.Bottom-d,d,d,0,90);path.AddArc(b.Left,b.Bottom-d,d,d,90,90);path.CloseFigure();return path;
    }
}
