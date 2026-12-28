# Encryption, for those who turn it on: a phone that trusts the laptop's certificate gets a key that only counts
# when encrypted, and all others go on as before. Python's ssl (OpenSSL) stands in for the iPhone.
import common as c, hashlib, http.client, json, os, pathlib, plistlib, socket, ssl, subprocess, time
from common import check, PHONE
class There(http.client.HTTPSConnection):  # the laptop by its name, but at the pretend network's address
    def __init__(s,a,name,trusts): super().__init__(name,a.port,timeout=60,context=trusts); s.at=(PHONE,a.port)
    def connect(s): s.sock=s._context.wrap_socket(socket.create_connection(s.at,s.timeout),server_hostname=s.host)
def ask(a,m,path,body=None,h={},name=None,trusts=None):
    x=There(a,name or NAME,trusts or trust); x.request(m,path,body,h); r=x.getresponse(); return r.status,r.read(),r.headers
def refused(**how):
    try: ask(a,"GET","/encrypted",**how); return False
    except ssl.SSLCertVerificationError as error: return error.verify_message
def certificate():
    p=plistlib.loads(a.phone("GET","Phone%20Drop.mobileconfig")[1]); inside=p["PayloadContent"][0]
    return p,inside,ssl.create_default_context(cadata=inside["PayloadContent"])
def bare(data):  # what the port says to these bytes
    with socket.create_connection((PHONE,a.port),timeout=5) as s: s.sendall(data); return s.recv(100)
a=c.App(8796,"--no-clipboard"); NAME=a.state()["name"].lower()+".local"; files=a.data/"files"
def stored(): return sorted(p.name for p in files.iterdir()) if files.exists() else []
try:
    check("off by default",not a.state()["encryption"] and not (a.data/"certificate.bin").exists()); check("nothing to install then",a.phone("GET","Phone%20Drop.mobileconfig")[0]==404 and a.phone("GET","encrypt")[0]==404)
    check("the page doesn't mention it",b'data-now=""' in a.phone("GET","")[1]); check("and the port doesn't speak it",not bare(b"\x16\x03\x01\x00\x05hello").startswith(b"\x15"))
    check("turned on",a.page("encryption/on")[0]==200 and a.state()["encryption"]); kept=(a.data/"certificate.bin").read_bytes(); check("what is kept can't be read",NAME.encode() not in kept and b"servers" not in kept)
    p,inside,trust=certificate(); check("the profile has one certificate",p["PayloadType"]=="Configuration" and len(p["PayloadContent"])==1 and inside["PayloadType"]=="com.apple.security.root"); check("the page offers it",b'data-now="not yet"' in a.phone("GET","")[1])
    r=ask(a,"GET","/encrypted"); check("whoever trusts it gets in",r[0]==200 and r[1]==b"yes" and r[2]["Access-Control-Allow-Origin"]=="*",r[:2])
    x=There(a,NAME,trust); x.connect(); shown=x.sock.getpeercert(); days=(ssl.cert_time_to_seconds(shown["notAfter"])-ssl.cert_time_to_seconds(shown["notBefore"]))/86400
    check("TLS 1.3, one name, at most 825 days",x.sock.version()=="TLSv1.3" and shown["subjectAltName"]==(("DNS",NAME),) and days<=825 and time.time()>ssl.cert_time_to_seconds(shown["notBefore"]),(x.sock.version(),days)); x.close()
    why=refused(name="other.local"); check("not under another name",why and "ostname mismatch" in why,why); why=refused(trusts=ssl.create_default_context()); check("not without the profile",why,why)

    # From the plain page to the encrypted one, and then the Shortcut with the new address
    old=a.key; id=a.state()["phones"][0]["id"]; before=stored(); seen=len(a.items()); r=a.phone("GET","encrypt"); check("the page tests the encrypted address",r[0]==200 and f"https://{NAME}:{a.port}" in r[1].decode() and f"connect-src 'self' https://{NAME}:{a.port}" in r[2]["Content-Security-Policy"] and b"{{" not in r[1])
    check("no new key unless encrypted",a.phone("POST","encrypt")[0]==404 and a.phone("POST","encrypt",h={"X-Phone-Drop-Encrypted":"yes"})[0]==404)
    r=ask(a,"POST",f"/{old}/encrypt"); new=json.loads(r[1]); key=new["address"].split("/")[3]; check("the new address",new["address"]==f"https://{NAME}:{a.port}/{key}/" and key!=old and "https%3A%2F%2F" in new["link"],new)
    check("until it is used, the old one works",a.phone("GET","box")[0]==200 and not a.state()["phones"][0]["encrypted"])
    def plain(what): r=a.send(text="secret",key=key); check(what,r[0]==403 and stored()==before and len(a.items())==seen,r[:2])
    plain("the new key is refused unencrypted, before its first use"); r=ask(a,"GET",f"/{key}/waiting"); check("the Shortcut links itself, and keeps an encrypted address",json.loads(r[1]).get("address")==new["address"],r[1])
    phones=a.state()["phones"]; check("the same phone, now encrypted",len(phones)==1 and phones[0]["id"]==id and phones[0]["encrypted"] and not phones[0]["lost"],phones); check("the old key is worthless",a.phone("GET","box",key=old)[0]==403 and ask(a,"GET",f"/{old}/box")[0]==403)
    plain("the new key is refused unencrypted, after it")
    with socket.create_connection((PHONE,a.port),timeout=10) as s:  # a large one is refused before it is there
        s.sendall(f"POST /{key}/send HTTP/1.1\r\nHost: x\r\nContent-Type: video/quicktime\r\nContent-Length: 900000000\r\n\r\nstart".encode()); check("and before anything is taken",b" 403 " in s.recv(200) and not list((a.data/"tmp").iterdir()))
    check("its page says that it is encrypted",b'data-now="yes"' in ask(a,"GET",f"/{key}/")[1])

    # Large files both ways, and a phone that doesn't encrypt
    data=os.urandom(1<<20)*60; h=hashlib.sha256(data).digest(); start=time.time(); r=ask(a,"POST",f"/{key}/send",data,{"Content-Type":"video/quicktime"}); up=time.time()-start; got=[f for f in files.iterdir() if f.stat().st_size==len(data)]
    check("60 MB from the phone",r[0]==200 and len(got)==1 and hashlib.sha256(got[0].read_bytes()).digest()==h,r[:2]); [f.unlink() for f in got]
    a.page("send/file/film.mov",data); start=time.time(); there=json.loads(ask(a,"GET",f"/{key}/get")[1])["files"][0]; check("files are fetched encrypted too",there.startswith(f"https://{NAME}:{a.port}/{key}/waiting/"),there)
    r=ask(a,"GET",there.split(str(a.port),1)[1]); print(f"  60 MB: {up:.1f} s from the phone, {time.time()-start:.1f} s to it"); check("60 MB to the phone",r[0]==200 and hashlib.sha256(r[1]).digest()==h); data=r=None
    other=a.key=a.link(); check("another phone links and sends as always",a.send(text="hello",key=other)[0]==200 and a.items()[0]["text"]=="hello" and [p["encrypted"] for p in a.state()["phones"]]==[True,False])
    check("a phone can link itself encrypted at once",ask(a,"GET",f"/{a.code()}/waiting")[0]==200)

    # It stays on, and off is off
    a.p.kill(); a.p.wait(); a.p=subprocess.Popen(a.p.args); end=time.time()+10
    while time.time()<end:
        try: ask(a,"GET","/encrypted"); break
        except OSError: time.sleep(.05)
    check("the same certificate and key after a restart",ask(a,"GET",f"/{key}/box")[0]==200 and certificate()[1]["PayloadContent"]==inside["PayloadContent"])
    check("turned off",a.page("encryption/off")[0]==200 and not (a.data/"certificate.bin").exists() and not bare(b"\x16\x03\x01\x00\x05hello").startswith(b"\x15")); check("the encrypted phone is marked as lost",[p["lost"] for p in a.state()["phones"]][:2]==[True,False]); before,seen=stored(),len(a.items()); plain("and its key still isn't good unencrypted")
    a.page("encryption/on"); check("turned on again, it is a new one",refused())
finally: a.stop()
c.done("encryption")
