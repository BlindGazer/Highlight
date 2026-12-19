"""In-memory HI fixture matcher. No screen capture or file output."""
import re
from PIL import Image, ImageDraw, ImageChops, ImageStat


def reference():
    im = Image.new('L',(1024,512),255); d = ImageDraw.Draw(im)
    d.rectangle((16,32,1007,479),outline=0); d.line((560,64,943,447),fill=0)
    for y,row in enumerate(('10001011111','10001000100','10001000100','11111000100','10001000100','10001000100','10001011111')):
        for x,c in enumerate(row):
            if c=='1':
                i,j=128+18*x,180+18*y; d.rectangle((i,j,i+17,j+17),fill=0)
    return im


def measure(frame, previous=None):
    im=frame.convert('L'); w,h=im.size; raw=im.tobytes(); ref=reference()
    # The test image has white top/bottom margins on a dark letterbox.
    for y in range(h):
        for run in re.finditer(b'\xff{64,}',raw[y*w:(y+1)*w]):
            x=run.start(); width=run.end()-x; height=round(width/2)
            if width>2048 or y+height>h: continue
            if y and raw[(y-1)*w+x:(y-1)*w+x+width]==run.group(): continue
            size=(width,height); crop=im.crop((x,y,x+width,y+height)); direct=ref.resize(size,Image.Resampling.BOX)
            def err(a,b,box):return ImageStat.Stat(ImageChops.difference(a,b).crop(box)).mean[0]
            glyph=(width//9,height//3,width//3,2*height//3)
            if err(crop,direct,glyph)>14: continue
            line=(width*55//100,height//8,width*93//100,height*7//8)
            # Sparse ink must not be diluted by surrounding white pixels.
            line_mask=direct.crop(line).point(lambda p: 255 if p < 250 else 0)
            if not line_mask.getbbox(): continue
            signal=ImageStat.Stat(ImageChops.invert(direct.crop(line)),line_mask).mean[0]
            residual=ImageStat.Stat(ImageChops.difference(crop.crop(line),direct.crop(line)),line_mask).mean[0]
            if residual > 0.45*signal or err(crop,direct,line)>4: continue
            if previous:
                stale=ref.resize(previous,Image.Resampling.BOX).resize(size,Image.Resampling.BILINEAR)
                if width<=previous[0] or err(crop,direct,line)>=0.85*err(crop,stale,line):continue
            return size
    return None


if __name__=='__main__':
    ref=reference(); small=(146,73); large=(542,271)
    assert measure(ref.resize(small,Image.Resampling.BOX))==small
    assert measure(Image.new('L',(700,400),255)) is None
    missing=ref.copy();ImageDraw.Draw(missing).rectangle((550,60,950,450),fill=255)
    assert measure(missing.resize(small,Image.Resampling.BOX)) is None
    for im,expected in [(ref.resize(large,Image.Resampling.BOX),large),(ref.resize(small,Image.Resampling.BOX).resize(large,Image.Resampling.BILINEAR),None)]:
        frame=Image.new('L',(700,400),32);frame.paste(im,(41,33));assert measure(frame,small)==expected
