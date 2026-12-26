import common as c, ctypes, time
from common import check, pic
from ctypes import wintypes
u=ctypes.WinDLL("user32"); k=ctypes.WinDLL("kernel32")
u.GetClipboardData.restype=wintypes.HANDLE; k.GlobalLock.argtypes=[wintypes.HANDLE]; k.GlobalLock.restype=ctypes.c_void_p; k.GlobalUnlock.argtypes=[wintypes.HANDLE]; k.GlobalAlloc.argtypes=[wintypes.UINT,ctypes.c_size_t]; k.GlobalAlloc.restype=wintypes.HANDLE; u.SetClipboardData.argtypes=[wintypes.UINT,wintypes.HANDLE]
def opened():
    for _ in range(40):
        if u.OpenClipboard(None): return
        time.sleep(.05)
    raise SystemExit('clipboard stayed busy')
def formats():
    opened(); out=[]; f=0
    while f:=u.EnumClipboardFormats(f): out.append(f)
    u.CloseClipboard(); return out
def text():
    opened(); h=u.GetClipboardData(13); v=ctypes.wstring_at(k.GlobalLock(h)) if h else None
    if h: k.GlobalUnlock(h)
    u.CloseClipboard(); return v
before=formats(); print("clipboard formats before:",before)
if before and 13 not in before: print("SKIPPED: clipboard holds something other than text, not touching it"); raise SystemExit
saved=text()
def ps(x): return c.subprocess.run(["powershell","-NoProfile","-STA","-Command",x],capture_output=True,text=True,encoding="utf-8",errors="replace").stdout.strip()
a=c.App(8798)
try:
    r=a.send("copy me 👋\nsecond",("Text.txt","text/plain",b"x")); check("text accepted",r[0]==200,r); check("text on clipboard",text()=="copy me 👋\r\nsecond",repr(text()))
    a.send("",("one.png","image/png",pic("PNG"))); check("one image: picture and file",8 in formats() and 15 in formats(),formats())
    r=ps("Add-Type -A System.Windows.Forms,System.Drawing; $i=[Windows.Forms.Clipboard]::GetImage(); \"$($i.Width)x$($i.Height) $($i.GetPixel(10,10).Name) $($i.GetPixel(390,290).Name)\"; [Windows.Forms.Clipboard]::GetFileDropList()"); check("Windows reads picture and file",r.startswith("400x300 ffc81e1e ff1e1ec8") and "one.png" in r,r)
    a.send("",("two.jpg","image/jpeg",pic("JPEG"))); a.send("",("three.jpg","image/jpeg",pic("JPEG")))
    r=ps("Add-Type -A System.Windows.Forms; [Windows.Forms.Clipboard]::GetFileDropList()"); check("several images paste together",[l.split("\\")[-1] for l in r.splitlines()]==["one.png","two.jpg","three.jpg"],r)
    i=[x for x in a.items() if x["kind"]=="text"][0]; a.page("copy/"+i["id"]); check("copy button",text()=="copy me 👋\r\nsecond")
    # The other way: what is copied here, for the phone.
    give=lambda: c.subprocess.run([c.EXE,"--copied","--port",str(a.port),"--data",str(a.data)],timeout=60).returncode
    got=lambda: [(x["name"],x["kind"]) for x in a.state()["waiting"]]
    check("copied text goes",give()==0 and got()==[("copy me 👋\nsecond","text")],got())
    a.page("copy/"+[x for x in a.items() if x.get("name")=="two.jpg"][0]["id"]); check("copied files go",give()==0 and got()[0]==("two.jpg","photo"),got())
    ps("Add-Type -A System.Windows.Forms,System.Drawing; $b=New-Object Drawing.Bitmap 301,200; $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(200,30,30)); $b.SetPixel(300,199,[Drawing.Color]::FromArgb(30,30,200)); [Windows.Forms.Clipboard]::SetImage($b)")
    ok=give()==0; import io,json; from PIL import Image; f=json.loads(a.phone("GET","collect")[1]); i=Image.open(io.BytesIO(a.phone("GET",f["photos"][-1].split(a.key+"/",1)[1])[1])); check("a copied picture goes as PNG",ok and got()[0][0].startswith("Copied 20") and i.format=="PNG" and i.size==(301,200) and i.convert("RGBA").getpixel((0,0))==(200,30,30,255) and i.convert("RGBA").getpixel((300,199))==(30,30,200,255),(got(),i.size,i.mode))
    check("nothing is left behind",not list((a.data/"tmp").iterdir())); opened(); u.EmptyClipboard(); u.CloseClipboard(); check("nothing copied: says no",give()==1)
finally:
    a.stop(); opened(); u.EmptyClipboard()
    if saved is not None:
        d=saved.encode("utf-16-le","surrogatepass")+b"\0\0"; h=k.GlobalAlloc(2,len(d)); ctypes.memmove(k.GlobalLock(h),d,len(d)); k.GlobalUnlock(h); u.SetClipboardData(13,h)
    u.CloseClipboard(); check("your clipboard text is back",text()==saved)
c.done("clip")
