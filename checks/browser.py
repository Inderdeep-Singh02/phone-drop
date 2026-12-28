# A browser without a window, for the checks that use the two pages like a person does. Edge is on every Windows.
import base64, json, os, pathlib, shutil, socket, struct, subprocess, tempfile, time, urllib.request
EDGE=os.environ.get("BROWSER") or r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
class Browser:
    def __init__(s,url,width=1000,height=900,dark=False,agent=None,downloads=None):
        s.home=tempfile.mkdtemp(prefix="phonedrop_browser_")
        s.p=subprocess.Popen([EDGE,"--headless=new","--remote-debugging-port=0",f"--user-data-dir={s.home}","--no-first-run","--no-default-browser-check","--disable-extensions","--disable-sync","about:blank"],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        port=pathlib.Path(s.home,"DevToolsActivePort")
        for _ in range(200):
            time.sleep(.1)
            if port.exists() and port.read_text().count("\n"): break
        at=port.read_text().split("\n")[0]; page=[p for p in json.load(urllib.request.urlopen(f"http://127.0.0.1:{at}/json")) if p["type"]=="page"][0]
        s.said=[]; s.number=0; s.left=b""; path=page["webSocketDebuggerUrl"].split(at,1)[1]; s.line=socket.create_connection(("127.0.0.1",int(at)),timeout=100)
        s.line.sendall(f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{at}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {base64.b64encode(os.urandom(16)).decode()}\r\n\r\n".encode())
        while b"\r\n\r\n" not in s.left: s.left+=s.line.recv(4096)
        s.left=s.left.split(b"\r\n\r\n",1)[1]
        for what in ("Page","Runtime","DOM","Network"): s.do(what+".enable")
        s.do("Emulation.setDeviceMetricsOverride",width=width,height=height,deviceScaleFactor=1,mobile=width<500)
        s.do("Emulation.setEmulatedMedia",features=[{"name":"prefers-color-scheme","value":"dark" if dark else "light"}])
        if agent: s.do("Network.setUserAgentOverride",userAgent=agent)
        if downloads: s.do("Browser.setDownloadBehavior",behavior="allow",downloadPath=str(downloads))
        s.go(url)
    def go(s,url): s.do("Page.navigate",url=url); s.until("document.readyState=='complete'"); time.sleep(.5)
    def part(s,n):
        while len(s.left)<n:
            more=s.line.recv(1<<20)
            if not more: raise OSError("the browser is gone")
            s.left+=more
        out,s.left=s.left[:n],s.left[n:]; return out
    def message(s):
        whole=b""
        while True:
            a,b=s.part(2); n=b&127; n=struct.unpack(">H",s.part(2))[0] if n==126 else struct.unpack(">Q",s.part(8))[0] if n==127 else n; whole+=s.part(n)
            if a&128: return json.loads(whole)
    def do(s,method,**what):
        s.number+=1; data=json.dumps({"id":s.number,"method":method,"params":what}).encode(); mask=os.urandom(4); n=len(data)
        head=bytes([129,128|n]) if n<126 else bytes([129,254])+struct.pack(">H",n) if n<65536 else bytes([129,255])+struct.pack(">Q",n)
        s.line.sendall(head+mask+bytes(x^mask[i%4] for i,x in enumerate(data)))
        while True:
            m=s.message()
            if m.get("id")==s.number:
                if "error" in m: raise RuntimeError(f"{method}: {m['error']}")
                return m["result"]
            if m.get("method")=="Page.javascriptDialogOpening": s.said.append(m["params"]["message"]); s.answer()
            if m.get("method")=="Runtime.exceptionThrown": s.said.append("ERROR "+json.dumps(m["params"])[:600])
    reply=True; words=""
    def answer(s):  # what a person does with a question in a window of its own
        data=json.dumps({"id":0,"method":"Page.handleJavaScriptDialog","params":{"accept":s.reply,"promptText":s.words}}).encode(); n=len(data)
        s.line.sendall((bytes([129,128|n]) if n<126 else bytes([129,254])+struct.pack(">H",n))+bytes(4)+data)
    def js(s,code):
        r=s.do("Runtime.evaluate",expression=code,awaitPromise=True,returnByValue=True,userGesture=True)
        if "exceptionDetails" in r: raise RuntimeError(json.dumps(r["exceptionDetails"])[:600])
        return r["result"].get("value")
    def until(s,code,seconds=20):
        end=time.time()+seconds
        while time.time()<end:
            try:
                if x:=s.js(code): return x
            except RuntimeError: pass
            time.sleep(.05)
        return None
    def drop(s,*paths,on="body"):  # real files and folders, from outside the browser
        x,y=s.js(f"(()=>{{const b=document.querySelector({json.dumps(on)}).getBoundingClientRect();return [b.x+b.width/2,Math.min(b.y+20,innerHeight-5)]}})()"); data={"items":[],"files":[str(p) for p in paths],"dragOperationsMask":1}
        for kind in ("dragEnter","dragOver","drop"): s.do("Input.dispatchDragEvent",type=kind,x=x,y=y,data=data)
    def choose(s,where,*paths): s.do("DOM.setFileInputFiles",files=[str(p) for p in paths],objectId=s.do("Runtime.evaluate",expression=f"document.querySelector({json.dumps(where)})")["result"]["objectId"])
    def picture(s,to,whole=True): pathlib.Path(to).write_bytes(base64.b64decode(s.do("Page.captureScreenshot",captureBeyondViewport=whole,**({"clip":{**s.js("({x:0,y:0,width:innerWidth,height:document.documentElement.scrollHeight})"),"scale":1}} if whole else {}))["data"]))
    def stop(s):
        subprocess.run(["taskkill","/T","/F","/PID",str(s.p.pid)],capture_output=True); s.p.wait()
        for _ in range(20):
            shutil.rmtree(s.home,ignore_errors=True)
            if not os.path.exists(s.home): break
            time.sleep(.2)
