import common as c, time, io, like_iphone
from common import check
from PIL import Image
code=c.pathlib.Path(__file__).parent; here=c.pathlib.Path(c.tempfile.mkdtemp(prefix='phonedrop_')); (here/"src.png").write_bytes(c.pic("PNG",(4032,3024)))
a=c.App(8797,"--no-clipboard")
try:
    for o in (1,6):
        h=here/f"o{o}.heic"
        r=c.subprocess.run(["powershell","-NoProfile","-ExecutionPolicy","Bypass","-File",str(code/"make_heic.ps1"),"-Png",str(here/"src.png"),"-Heic",str(h),"-Orientation",str(o)],capture_output=True,text=True)
        if r.returncode or not h.exists(): print("could not make test HEIC",o,r.stderr[:500]); continue
        d=h.read_bytes(); t=time.time(); st,b,_=a.send(f"IMG_{o}",(f"IMG_{o}.HEIC","image/heic",d)); dt=time.time()-t; i=a.items()[0]
        check(f"heic orientation {o} -> jpg ({len(d)} bytes, {dt:.1f}s)",i["name"]==f"IMG_{o}.jpg",(st,b,i,(a.data/'log.txt').read_text()[-600:]))
        if i["name"].endswith(".jpg"):
            g=Image.open(io.BytesIO(a.req("GET","/file/"+i["id"])[1])).convert("RGB"); print("  size",g.size,"brand",d[8:12],"top-left",g.getpixel((50,50)),"bottom-right",g.getpixel((g.width-50,g.height-50)))
        check("  original not left behind",not list((a.data/"files").glob("*.HEIC")))
    # what an iPhone writes into a photo
    for o in (1,6):
        h=here/f"o{o}.heic"; a.send("IMG_5",("IMG_5.HEIC","image/heic",like_iphone.put(h.read_bytes(),o))); i=a.items()[0]; d=a.req("GET","/file/"+i["id"])[1]; g=Image.open(io.BytesIO(d)); x=g.getexif(); e=x.get_ifd(0x8769); p=x.get_ifd(0x8825)
        check(f"date, time zone and camera stay ({o})",(e.get(0x9003),e.get(0x9011),x.get(0x10F),x.get(0x110),e.get(0x829D),e.get(0xA434))==("2026:12:24 18:30:05","+05:30","Apple","iPhone 16",1.78,"iPhone 16 back camera 5.96mm f/1.78"),(dict(x),(a.data/'log.txt').read_text()[-300:]))
        check(f"so does the place ({o})",(p.get(1),p.get(2),p.get(3),p.get(4),p.get(6))==("N",(12,58,17.76),"E",(77,35,40.56),920.5),p); check(f"and Apple's own notes ({o})",e.get(0x927C)==like_iphone.NOTES)
        check(f"upright, and turned only once ({o})",g.size==((4032,3024) if o==1 else (3024,4032)) and x.get(0x112)==1 and (e.get(0xA002),e.get(0xA003))==g.size and e.get(0xA001,1)==1,(g.size,x.get(0x112),e.get(0xA002),e.get(0xA003),e.get(0xA001)))
        g=g.convert("RGB"); red=lambda p: g.getpixel(p)[0]>150; check(f"the right way round ({o})",red((50,50)) and not red((g.width-50,g.height-50)) and red((50,g.height-50))==(o==1),[g.getpixel(p) for p in ((50,50),(50,g.height-50))])
    b=io.BytesIO(); x=Image.Exif(); x[0x112]=6; x[0x10F]="Apple"; x[0x132]="2026:12:24 18:30:05"; Image.new("RGB",(64,48),(200,30,30)).save(b,"JPEG",exif=x); a.send("",("IMG_8.JPG","image/jpeg",b.getvalue())); check("a JPG isn't touched",(a.data/"files"/"IMG_8.JPG").read_bytes()==b.getvalue())
    like_iphone.NOTES*=200; a.send("",("IMG_10.HEIC","image/heic",like_iphone.put((here/"o6.heic").read_bytes(),6))); x=Image.open(a.data/"files"/"IMG_10.jpg").getexif(); check("very long notes don't cost the date and place",x.get_ifd(0x8769).get(0x9003)=="2026:12:24 18:30:05" and x.get_ifd(0x8825).get(2)==(12,58,17.76) and x.get(0x112)==1)
    broken=like_iphone.put((here/"o6.heic").read_bytes(),6); at=broken.rfind(b"MM\0*"); broken=broken[:at+8]+b"\xff"*200+broken[at+208:]; a.send("",("IMG_7.HEIC","image/heic",broken)); check("damaged details don't cost the photo",a.items()[0]["name"]=="IMG_7.jpg",(a.items()[0],(a.data/'log.txt').read_text()[-300:]))
    f=a.data/"files"; (f/"IMG_9.jpg").write_bytes(b"keep me"); d=(here/"o1.heic").read_bytes(); a.send("",("IMG_9.HEIC","image/heic",d)); a.send("",("IMG_9.HEIC","image/heic",d))
    check("existing photo not replaced",(f/"IMG_9.jpg").read_bytes()==b"keep me" and [x["name"] for x in a.items()[:2]]==["IMG_9 (3).jpg","IMG_9 (2).jpg"],[x["name"] for x in a.items()[:3]])
    bad=d[:200]; a.send("",("bad.HEIC","image/heic",bad)); check("broken HEIC kept as it is",(f/"bad.HEIC").exists() and (f/"bad.HEIC").read_bytes()==bad,a.items()[0])
    check("no temporary files left",not list((a.data/"tmp").iterdir()))
finally: a.stop(); c.shutil.rmtree(here,ignore_errors=True)
c.done("heic")
