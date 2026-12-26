import common as c, time, io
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
    f=a.data/"files"; (f/"IMG_9.jpg").write_bytes(b"keep me"); d=(here/"o1.heic").read_bytes(); a.send("",("IMG_9.HEIC","image/heic",d)); a.send("",("IMG_9.HEIC","image/heic",d))
    check("existing photo not replaced",(f/"IMG_9.jpg").read_bytes()==b"keep me" and [x["name"] for x in a.items()[:2]]==["IMG_9 (3).jpg","IMG_9 (2).jpg"],[x["name"] for x in a.items()[:3]])
    bad=d[:200]; a.send("",("bad.HEIC","image/heic",bad)); check("broken HEIC kept as it is",(f/"bad.HEIC").exists() and (f/"bad.HEIC").read_bytes()==bad,a.items()[0])
    check("no temporary files left",not list((a.data/"tmp").iterdir()))
finally: a.stop(); c.shutil.rmtree(here,ignore_errors=True)
c.done("heic")
