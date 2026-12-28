# Reaching the laptop: the code with numbers, a port that is taken, and staying awake.
import common as c, ctypes, http.client, os, pathlib, re, shutil, socket, subprocess, sys, tempfile, time
from common import check, PHONE
from scan import scan
try: from browser import Browser
except ImportError: Browser=None
OWN="127.0.0.1"; me=pathlib.Path(sys.executable).stem.lower()
def held(address,port): s=socket.socket(); s.bind((address,port)); s.listen(); return s  # by another program: this one
PATIENCE=int(os.environ.get("PATIENCE",30))  # other work on this computer can make everything slow
def soon(ok,seconds=PATIENCE):
    end=time.time()+seconds
    while not ok() and time.time()<end: time.sleep(.1)
    return ok()
def kept_awake(): state=ctypes.c_ulong(); assert ctypes.WinDLL("powrprof").CallNtPowerInformation(16,None,0,ctypes.byref(state),4)==0; return bool(state.value&1)
class Copy(c.App):
    """Finds its page and its phones' port the way the program does."""
    def __init__(s,usual,data=None,wait=True):
        s.usual=usual; s.data=data or pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_")); (s.data/"networks.json").write_text('{"test": "Test network"}'); s.start(wait)
    def start(s,wait=True):
        s.p=subprocess.Popen([c.EXE,"--tray","--port",str(s.usual),"--data",str(s.data),"--save-to",str(s.data/"files"),"--no-clipboard","--pretend-network",PHONE]); end=time.time()+PATIENCE
        while time.time()<end and s.p.poll() is None:
            try:
                if not wait or s.net()["address"] or s.state()["shut"]: return
            except (OSError,ValueError,KeyError,http.client.HTTPException): pass
            time.sleep(.05)
    def net(s,state=None): return next((n for n in (state or s.state())["networks"] if n["id"]=="test"),{"address":None})
    def noted(s,file):
        try: usual,port=(s.data/file).read_text().split(); return int(port) if int(usual)==s.usual else None
        except OSError: return None
    phones=property(lambda s: s.noted("port.txt") or s.usual); page_port=property(lambda s: s.noted("page-port.txt") or s.phones)
    def req(s,m,path,body=None,h={},host=None,addr=OWN):
        port=s.phones if addr==PHONE else s.page_port; k=http.client.HTTPConnection(addr,port,timeout=PATIENCE+10); k.request(m,path,body,{"Host":f"{host or ('localhost' if addr==OWN else addr)}:{port}",**h}); r=k.getresponse(); return r.status,r.read(),r.headers
    def address(s,query=""): return scan(s.req("GET","/code.svg"+query)[1].decode())
    def until(s,ok): return soon(lambda: ok(s.state()))
    def gets_in(s,key):
        try: return s.phone("GET","box",key=key)[0]==200
        except OSError: return False
    def stop(s,tidy=True): s.p.kill(); s.p.wait(); tidy and shutil.rmtree(s.data,ignore_errors=True)
copies=[]; ports=iter(range(8730+c.SHIFT,8760+c.SHIFT))
def copy(usual=None,**more): copies.append(Copy(usual or next(ports),**more)); return copies[-1]
def part(test):
    try: test()
    except Exception as error: check(f"{test.__name__} ran to its end",False,repr(error))
    finally:
        while copies: copies.pop().stop()  # one at a time

def by_number():
    a=copy(); name=socket.gethostname(); url=a.address(); want=f"{name.lower()}.local" if re.fullmatch("[-_A-Za-z0-9]+",name) else PHONE
    check("the code has the laptop's whole name",re.fullmatch(rf"http://{re.escape(want)}:{a.usual}/\w{{14}}/",url),len(url)); check("and the state says which name",a.state()["name"].lower()==name.lower())
    n=a.net(); check("the page knows the address in numbers",n["address"]==PHONE and not n["quiet"] and not n["vpn"],n)
    numbers=a.address(f"?on={PHONE}&7"); check("a second code has it",numbers==url.replace(want,PHONE),numbers)
    check("but only one that is listened on",a.req("GET","/code.svg?on=192.0.2.1")[0]==404 and a.req("GET",f"/code.svg?on={PHONE}",addr=PHONE)[0]==404)
    key=a.link(); check("which links a phone",a.gets_in(key) and len(a.state()["phones"])==1)

def awake():
    a=copy(); key=a.link(); before=kept_awake(); s=socket.create_connection((PHONE,a.phones)); s.sendall(f"POST /{key}/send HTTP/1.1\r\nHost: x\r\nContent-Type: video/quicktime\r\nContent-Length: {50<<20}\r\n\r\n".encode())
    s.sendall(b"x"*100_000); time.sleep(.4); check("a small part doesn't keep the laptop awake",kept_awake()==before); s.sendall(b"x"*(3<<20)); check("a large one does",soon(kept_awake)); 
    time.sleep(20); on=kept_awake(); time.sleep(10); check("a phone that stops halfway doesn't for long",on and soon(lambda: kept_awake()==before),(before,on,kept_awake()))
    a.page("disapprove/test"); s.settimeout(10)
    try: left=s.recv(99)
    except OSError: left=b""
    check("leaving the network cuts it off, and nothing stays behind",b" 200 " not in left and soon(lambda: not list((a.data/"tmp").iterdir()))); a.page("approve/test"); check("and coming back works",a.gets_in(key) and a.send("again",key=key)[0]==200)

def taken_before_any_phone():
    usual=next(ports); other=held(OWN,usual); a=copy(usual); check("no phone yet: takes another port",a.p.poll() is None and a.phones!=usual and a.page_port==a.phones and a.state()["shut"] is None,(a.phones,a.page_port))
    check("the code has the new one",f":{a.phones}/" in a.address()); key=a.link(); new=a.phones; file=a.data/"for the phone.txt"; file.write_text("x"*3000)
    r=subprocess.run([c.EXE,"--port",str(usual),"--data",str(a.data),str(file)],timeout=20).returncode; check("still one copy at a time, and it gets the files",r==0 and [w["name"] for w in a.state()["waiting"]]==[file.name],(r,a.state()["waiting"]))
    other.close(); a.stop(tidy=False); a.start(); check("it's remembered, also when the old one is free again",a.phones==new and a.gets_in(key) and "taken" in (a.data/"log.txt").read_text())

def taken_with_a_phone():
    a=copy(); key=a.link(); a.stop(tidy=False); other=held(OWN,a.usual); a.start()
    check("only the page has to move, if the phone's way is free",a.phones==a.usual and a.page_port!=a.usual and a.gets_in(key) and a.state()["shut"] is None,(a.phones,a.page_port)); other.close(); a.stop(tidy=False)
    other=held(PHONE,a.usual); a.start(); s=a.state(); check("the phone's way is taken: the page says so, and by whom",a.page_port==a.usual and s["shut"] and s["shut"]["why"]=="program" and s["shut"]["name"].lower()==me and s["port"]==a.usual and len(s["phones"])==1 and not a.net(s)["address"],s["shut"])
    other.close(); check("once it's free, the phone gets in by itself",a.until(lambda s: s["shut"] is None) and a.gets_in(key)); a.stop(tidy=False)
    other=held(PHONE,a.usual); a.start(); check("a website can't change it",a.req("POST","/api/change-port")[0]==403 and a.phones==a.usual); r=a.page("change-port"); s=a.state()
    check("another port if the person wants it",r[0]==200 and s["shut"] is None and s["port"]==a.phones!=a.usual and s["phones"]==[],(r[:2],s["shut"])); check("the old address is no good any more",not a.gets_in(key)); check("and the code links again",a.gets_in(a.link()))
    page=a.page_port; other.close(); a.stop(tidy=False); a.start(); check("page and phones share it from the next start",page==a.usual and a.page_port==a.phones!=a.usual)

def taken_on_the_network():
    usual=next(ports); other=held(PHONE,usual); a=copy(usual); check("taken only on the network, no phone yet: another one",a.until(lambda s: a.net(s)["address"]==PHONE) and a.phones!=usual and a.page_port==usual and a.state()["shut"] is None,a.state()["shut"]); check("and it works",a.gets_in(a.link())); other.close()

def reserved():
    ranges=subprocess.run(["netsh","int","ipv4","show","excludedportrange","protocol=tcp"],capture_output=True,text=True).stdout
    for first,last in re.findall(r"^\s*(\d+)\s+(\d+)",ranges,re.M):
        for port in range(int(first)+3,int(last)):
            try: held(OWN,port).close()
            except OSError as error:
                if error.winerror==10013: break
        else: continue
        a=copy(port); check("reserved by Windows, no phone yet: another one",a.phones!=port and a.state()["shut"] is None); key=a.link(); a.stop(tidy=False); (a.data/"port.txt").unlink(missing_ok=True); a.start()
        s=a.state(); check("with a phone: the page opens and says that it's Windows",s["shut"]=={"why":"windows","name":None} and len(s["phones"])==1,s["shut"]); return
    print("nothing is reserved here, so that wasn't tested")

def page():
    if not Browser: return print("no browser.py here, so the page wasn't tested")
    a=copy(); key=a.link(); a.stop(tidy=False); other=held(PHONE,a.usual); a.start(); b=Browser(f"http://localhost:{a.page_port}/"); text=lambda x: b.js(f"document.querySelector('{x}').innerText"); shown=lambda x: b.js(f"!!document.querySelector('{x}').offsetParent")
    try:
        check("the page says what is in the way",b.until("document.querySelector('#here').innerText.includes('is using port')") and shown("#setup") and not shown("#step2") and text("#setup-title")=="Your phone can't reach this laptop",text("#setup"))
        b.js("document.querySelector('#here button').click()"); check("it asks before phones have to be linked again",b.said and "scan the code again" in b.said[-1],b.said); check("then there is a code",b.until("!!document.querySelector('#code').offsetParent") and a.state()["shut"] is None and not b.js("document.querySelector('#help').open"))
        b.js("document.querySelector('#help summary').click()"); check("the second code has numbers",b.until("document.querySelector('#tips img')?.naturalWidth") and scan(b.js("fetch(document.querySelector('#tips img').src).then(x=>x.text())")).startswith(f"http://{PHONE}:{a.phones}/"),text("#help")); check("next to what to look at",all(x in text("#tips") for x in ("same network. The laptop is on Test network","VPN","hotspot")),text("#tips"))
        a.link(); check("once the phone is linked, all that is gone",b.until("!document.querySelector('#setup').offsetParent")); check("no errors on the page",not [x for x in b.said if x.startswith("ERROR")],b.said)
    finally: b.stop(); other.close()

try:
    for test in (page,awake,by_number,taken_before_any_phone,taken_with_a_phone,taken_on_the_network,reserved): part(test)
finally: [a.stop() for a in copies]
c.done("reaching the laptop")
