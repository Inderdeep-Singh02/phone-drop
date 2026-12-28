# What somebody else could try: on the same network, from another account here, or with a file that arrives.
# Harmless: the libraries it puts next to the program are copies of Windows' own.
import common as c, ctypes, pathlib, shutil, subprocess, tempfile, threading, time
from ctypes import wintypes as w
from common import check, PHONE
kernel=ctypes.WinDLL("kernel32"); kernel.OpenProcess.restype=w.HANDLE; windows=pathlib.Path(r"C:\Windows\System32"); EXE=pathlib.Path(c.EXE)
kernel.SetErrorMode(0x8003)  # the programs started here take this over, so nothing pops up if one can't start
for name,takes in (("CloseHandle",[w.HANDLE]),("K32EnumProcessModulesEx",[w.HANDLE,ctypes.c_void_p,w.DWORD,ctypes.c_void_p,w.DWORD]),("K32GetModuleFileNameExW",[w.HANDLE,w.HMODULE,w.LPWSTR,w.DWORD])): getattr(kernel,name).argtypes=takes
def libraries(pid):
    process=kernel.OpenProcess(0x410,False,pid); found=(w.HMODULE*2048)(); size=w.DWORD(); path=ctypes.create_unicode_buffer(1024); paths=[]
    kernel.K32EnumProcessModulesEx(process,found,ctypes.sizeof(found),ctypes.byref(size),3)
    for one in found[:size.value//ctypes.sizeof(w.HMODULE)]: kernel.K32GetModuleFileNameExW(process,one,path,1024); paths.append(pathlib.Path(path.value))
    kernel.CloseHandle(process); return [p for p in paths if p.suffix.lower()!=".exe"]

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
        a=c.App(port,"--no-clipboard"); watching=threading.Thread(target=watch); watching.start(); a.send("",("a.heic","image/heic",heic or b"\0\0\0\x18ftypheic not really"))
        def look():  # what it needs for that is loaded long before GitHub answers
            try: a.page("look-for-updates")
            except OSError: pass
        threading.Thread(target=look,daemon=True).start(); time.sleep(3); busy=False; watching.join(); return folder,sorted(seen)
    except SystemExit as why: return folder,[folder/str(why)]  # it took one of them, and couldn't start with it
    finally:
        busy=False
        if a: a.stop()
        c.EXE=str(EXE); shutil.rmtree(folder,ignore_errors=True)
first=loaded(8790)[1]; usual=sorted({p.name.lower() for p in first if str(p.parent).lower()==str(windows).lower()}-{"ntdll.dll"}); beside={name:(windows/name).read_bytes() for name in usual}
check("knows what it loads",{"winhttp.dll","userenv.dll","windowscodecs.dll","d2d1.dll","dxgi.dll"}<=set(usual),first)
manifest='<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">'+"".join(f'<file name="{name}"/>' for name in usual)+"</assembly>"
for port,(what,extra) in enumerate((("",{}),(" with a .local file",{"PhoneDrop.exe.local":b""}),(" with a .manifest file",{"PhoneDrop.exe.manifest":manifest.encode()})),8791):
    folder,now=loaded(port,{**beside,**extra}); own=[p.name for p in now if folder in p.parents]; check("nothing is loaded from its own folder"+what,not own and len(now)>=len(usual)-5,own or len(now))
c.done("security")
