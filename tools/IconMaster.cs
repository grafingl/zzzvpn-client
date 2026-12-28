// Silhouette in source-pixel coordinates. Keep black strokes and detached stripes.
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Drawing.Drawing2D;

public static class ZzzIconMaster {
  static readonly int[][] Outline={
    new int[]{77,618,88,517,122,478,139,417,93,422,155,267,257,264,307,205,302,239,400,231,431,195,717,181,706,237,918,225,948,277,920,396,877,435,903,432,936,473,897,595,893,603,926,603,867,739,816,740,762,815,736,843,194,843,172,795,121,795,175,663,149,664,153,654,119,656},
    new int[]{159,258,214,199,244,199,190,258},
    new int[]{212,258,265,199,295,199,242,258},
    new int[]{773,816,821,748,840,748,792,816},
    new int[]{802,816,850,748,870,748,824,816}
  };
  public static void Build(string input,string output) {
    using(var source=new Bitmap(input))
    using(var mask=new Bitmap(4096,4096,PixelFormat.Format32bppArgb))
    using(var rgba=new Bitmap(1024,1024,PixelFormat.Format32bppArgb)){
      if(source.Width!=1024||source.Height!=1024)throw new ArgumentException("Expected 1024x1024 master");
      using(var g=Graphics.FromImage(mask)){
        g.PixelOffsetMode=PixelOffsetMode.Half;
        foreach(var poly in Outline){
          var vertices=new Point[poly.Length/2];
          for(int i=0;i<vertices.Length;i++)vertices[i]=new Point(4*poly[2*i],4*poly[2*i+1]);
          g.FillPolygon(Brushes.White,vertices);
        }
      }
      var bits=mask.LockBits(new Rectangle(0,0,4096,4096),ImageLockMode.ReadOnly,PixelFormat.Format32bppArgb);
      var alpha=new byte[4096*bits.Stride];
      System.Runtime.InteropServices.Marshal.Copy(bits.Scan0,alpha,0,alpha.Length);
      mask.UnlockBits(bits);
      for(int y=170;y<860;y++)for(int x=65;x<958;x++){
        int coverage=0;
        for(int dy=0;dy<4;dy++)for(int dx=0;dx<4;dx++)
          if(alpha[(y*4+dy)*bits.Stride+(x*4+dx)*4+3]!=0)coverage++;
        if(coverage==0)continue;
        var col=source.GetPixel(x,y);
        // Extend inward pigment only where the sampling kernel touches the contour.
        bool edge=false;
        for(int j=-2;j<=2&&!edge;j++)for(int i=-2;i<=2;i++)
          if(alpha[((y+j)*4+2)*bits.Stride+((x+i)*4+2)*4+3]==0){edge=true;break;}
        if(edge){
          int best=col.R+col.G+col.B;
          for(int j=-2;j<=2;j++)for(int i=-2;i<=2;i++){
            if(alpha[((y+j)*4+2)*bits.Stride+((x+i)*4+2)*4+3]==0)continue;
            var candidate=source.GetPixel(x+i,y+j);
            int score=candidate.R+candidate.G+candidate.B-8*(i*i+j*j);
            if(score>best){best=score;col=candidate;}
          }
        }
        rgba.SetPixel(x,y,Color.FromArgb((coverage*255+8)/16,col));
      }
      rgba.Save(output,ImageFormat.Png);
    }
  }
}
