# What somebody else could try: on the same network, from another account here, or with a file that arrives.
# Harmless: the libraries it puts next to the program are copies of Windows' own.
import common as c, ctypes, http.client, json, pathlib, shutil, socket, ssl, subprocess, tempfile, threading, time
from ctypes import wintypes as w
from common import check, PHONE
kernel=ctypes.WinDLL("kernel32"); kernel.OpenProcess.restype=w.HANDLE; windows=pathlib.Path(r"C:\Windows\System32"); EXE=pathlib.Path(c.EXE)
kernel.SetErrorMode(0x8003)  # the programs started here take this over, so nothing pops up if one can't start
for name,takes in (("CloseHandle",[w.HANDLE]),("K32EnumProcessModulesEx",[w.HANDLE,ctypes.c_void_p,w.DWORD,ctypes.c_void_p,w.DWORD]),("K32GetModuleFileNameExW",[w.HANDLE,w.HMODULE,w.LPWSTR,w.DWORD]),("K32GetProcessMemoryInfo",[w.HANDLE,ctypes.c_void_p,w.DWORD])): getattr(kernel,name).argtypes=takes
def libraries(pid):
    process=kernel.OpenProcess(0x410,False,pid); found=(w.HMODULE*2048)(); size=w.DWORD(); path=ctypes.create_unicode_buffer(1024); paths=[]
    kernel.K32EnumProcessModulesEx(process,found,ctypes.sizeof(found),ctypes.byref(size),3)
    for one in found[:size.value//ctypes.sizeof(w.HMODULE)]: kernel.K32GetModuleFileNameExW(process,one,path,1024); paths.append(pathlib.Path(path.value))
    kernel.CloseHandle(process); return [p for p in paths if p.suffix.lower()!=".exe"]
def most_memory(pid):  # it ever had to itself, in MB
    process=kernel.OpenProcess(0x410,False,pid); info=(ctypes.c_size_t*9)(); kernel.K32GetProcessMemoryInfo(process,info,72); kernel.CloseHandle(process); return info[8]/2**20

# Libraries come from Windows only, also when the program is in Downloads
here=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_")); (here/"a.png").write_bytes(c.pic("PNG"))  # a real iPhone picture: Microsoft's decoders for it load more
subprocess.run(["powershell","-NoProfile","-ExecutionPolicy","Bypass","-File",str(pathlib.Path(__file__).parent/"make_heic.ps1"),str(here/"a.png"),str(here/"a.heic")],capture_output=True)
heic=(here/"a.heic").read_bytes() if (here/"a.heic").exists() else b""; shutil.rmtree(here,ignore_errors=True); check("could make a HEIC to test with",heic)
def loaded(port,around={}):  # everything it loads while it does a bit of everything, with these files around it
    folder=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_beside_")); shutil.copy(EXE,folder/"PhoneDrop.exe"); c.EXE=str(folder/"PhoneDrop.exe")
    for name,data in around.items(): (folder/name).write_bytes(data)
    a,seen,busy=None,set(),True
    def watch():
        while busy: seen.update(libraries(a.p.pid)); time.sleep(.005)
    try:
        a=c.App(port,"--no-clipboard"); watching=threading.Thread(target=watch); watching.start(); a.send("",("a.heic","image/heic",heic or b"\0\0\0\x18ftypheic not really")); a.page("encryption/on")
        with socket.create_connection((PHONE,a.port),timeout=5) as s:
            trusting=ssl.create_default_context(); trusting.check_hostname=False; trusting.verify_mode=ssl.CERT_NONE
            try: trusting.wrap_socket(s).close()
            except OSError: pass  # older ones don't have it
        def look():  # what it needs for that is loaded long before GitHub answers
            try: a.page("look-for-updates")
            except OSError: pass
        threading.Thread(target=look,daemon=True).start(); time.sleep(3); busy=False; watching.join(); return folder,sorted(seen)
    except SystemExit as why: return folder,[folder/str(why)]  # it took one of them, and couldn't start with it
    finally:
        busy=False
        if a: a.stop()
        c.EXE=str(EXE); shutil.rmtree(folder,ignore_errors=True)
first=loaded(8710)[1]; usual=sorted({p.name.lower() for p in first if str(p.parent).lower()==str(windows).lower()}-{"ntdll.dll"}); beside={name:(windows/name).read_bytes() for name in usual}
check("knows what it loads",{"winhttp.dll","userenv.dll","windowscodecs.dll","d2d1.dll","dxgi.dll"}<=set(usual),first)
manifest='<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">'+"".join(f'<file name="{name}"/>' for name in usual)+"</assembly>"
for port,(what,extra) in enumerate((("",{}),(" with a .local file",{"PhoneDrop.exe.local":b""}),(" with a .manifest file",{"PhoneDrop.exe.manifest":manifest.encode()})),8711):
    folder,now=loaded(port,{**beside,**extra}); own=[p.name for p in now if folder in p.parents]; check("nothing is loaded from its own folder"+what,not own and len(now)>=len(usual)-5,own or len(now))

# Strangers on the network can't take all the room, and nobody who is really sending is cut off
def line(a,start=b"",own=None):  # one connection to the phone's side, maybe from an address of its own
    s=socket.create_connection((PHONE,a.port),timeout=5,source_address=(own,0) if own else None); s.sendall(start); return s
def is_open(s):  # and nothing was said yet
    s.setblocking(False)
    try: return s.recv(1) is None
    except BlockingIOError: return True
    except OSError: return False
a=c.App(8714,"--no-clipboard")
try:
    half=b"GET /nope/ HTTP/1.1\r\nHost: x\r\nX: "+b"a"*1000; many=[]
    for _ in range(60):
        try: many.append(line(a,half))
        except OSError: pass
    time.sleep(.5); left=sum(map(is_open,many)); check("one address gets a few dozen connections",0<left<=32,left)
    other=http.client.HTTPConnection(PHONE,a.port,timeout=5,source_address=("127.0.0.9",0)); other.request("GET",f"/{a.key}/box"); check("others still get in",other.getresponse().status==200)
    check("and this computer's page",a.req("GET","/api/state")[0]==200)
    slow=line(a,f"POST /{a.key}/send HTTP/1.1\r\nHost: x\r\nContent-Type: video/quicktime\r\nContent-Length: 9\r\n\r\n".encode(),"127.0.0.8"); idle=line(a,own="127.0.0.7"); start=time.time()
    for _ in range(8): slow.sendall(b"x"); time.sleep(8.2)
    check("a minute later the unfinished ones are gone",not any(map(is_open,many)) and not is_open(idle),sum(map(is_open,many)))
    slow.sendall(b"x"); slow.settimeout(10); answer=slow.recv(200); check(f"a slow upload of {time.time()-start:.0f} s gets through",b" 200 " in answer,answer)
    r=a.req("GET","/code.svg"); check("other websites can't show the code",r[2]["Cross-Origin-Resource-Policy"]=="same-origin"); check("both names of the page work",a.req("GET","/api/state",host="127.0.0.1")[0]==200 and a.req("GET","/api/state",host="localhost")[0]==200)
finally: a.stop()

# A phone that was linked and isn't friendly any more
a=c.App(8715,"--no-clipboard")
try:
    form=lambda body: a.phone("POST","send",body,{"Content-Type":"multipart/form-data; boundary=B"})
    before=most_memory(a.p.pid); r=form(b"--B\r\n\r\nhello\r\n--B--\r\n"); check("a part that doesn't say what it is",r[0]==400 and b"went wrong" not in r[1],r[:2])
    r=form(b'--B\r\nContent-Disposition: form-data; name="a"\r\n\r\n\r\n'*200_000+b"--B--\r\n"); check("200,000 parts are refused",r[0]==400,r[:2])
    r=form(b"--B\r\n"+b"\xff"*15_000_000+b"\r\n\r\nx\r\n--B--\r\n"); check("15 MB about a part are refused",r[0]==400,r[:2])
    now=most_memory(a.p.pid); check(f"none of that needs much memory ({before:.0f} -> {now:.0f} MB)",now-before<40)
    a.send(file=("a.jpg","image/jpeg",b"\xff\xd8\xff"+bytes(60_000_000))); before=most_memory(a.p.pid); one=json.loads(a.req("GET","/api/state")[1])["items"][0]["id"]; r=a.req("GET","/file/"+one); now=most_memory(a.p.pid)
    check(f"a large picture is shown bit by bit ({before:.0f} -> {now:.0f} MB)",r[0]==200 and len(r[1])==60_000_003 and now-before<20); r=None
    here,many=[f"127.0.0.{n}" for n in range(10,14)],[]; free=shutil.disk_usage(a.data).free
    for own in here:
        for _ in range(30): many.append(line(a,f"POST /{a.key}/send HTTP/1.1\r\nHost: x\r\nContent-Type: video/quicktime\r\nContent-Length: {5<<30}\r\n\r\nx".encode(),own))
    time.sleep(1); taken=sum(map(is_open,many)); check(f"space is promised once: {taken} times 5 GB of {free>>30} GB",taken*(5<<30)<=free)
    for s in many: s.close()
    time.sleep(.5); check("and is there again after that",a.send(text="hello")[0]==200)
finally: a.stop()
c.done("security")
