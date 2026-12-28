# Turning on encryption with the two pages, like a person does. The browser (without a window) finds the laptop by
# its name at the pretend network's address, and trusts its certificate the second time, as an iPhone would then.
import base64, browser, common as c, hashlib, json, os, pathlib, plistlib, ssl, socket, sys, time
from common import check, PHONE
AGENT="Mozilla/5.0 (iPhone; CPU iPhone OS 26_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.5 Mobile/15E148 Safari/604.1"; PICTURES=os.environ.get("PICTURES")
def open_with(url,*flags,**how):
    start=browser.subprocess.Popen; browser.subprocess.Popen=lambda what,**more: start([*what,*flags],**more)
    try: return browser.Browser(url,**how)
    finally: browser.subprocess.Popen=start
def picture(b,name):
    if not PICTURES: return
    for dark in (False,True): b.do("Emulation.setEmulatedMedia",features=[{"name":"prefers-color-scheme","value":"dark" if dark else "light"}]); time.sleep(.2); b.picture(pathlib.Path(PICTURES)/f"{name}{'_dark' if dark else ''}.png")
def shown(b,at): return b.js(f"(e=>!!e&&!!e.offsetParent)(document.getElementById('{at}'))")
a=c.App(8801,"--no-clipboard"); opened=[]
try:
    name=a.state()["name"].lower()+".local"; plain,there=f"http://{name}:{a.port}",f"https://{name}:{a.port}"; finds=f"--host-resolver-rules=MAP {name} {PHONE}"
    b=open_with(f"http://127.0.0.1:{a.port}/"); opened.append(b); b.js("document.getElementById('open-settings').click()"); b.until("!document.getElementById('settings').hidden"); check("off, and says what it is for",not b.js("document.getElementById('encryption').checked") and "networks that others use" in b.js("document.getElementById('about-encryption').textContent"))
    p=open_with(f"{plain}/{a.key}/",finds,width=390,height=844,agent=AGENT); opened.append(p); check("the phone's page says nothing about it",not shown(p,"encryption")); p.stop(); opened.remove(p)
    b.js("document.getElementById('encryption').click()"); check("one click turns it on",b.until("document.getElementById('encryption').checked&&/link your iPhone again/.test(document.getElementById('about-encryption').textContent)") and a.state()["encryption"]); picture(b,"laptop_on")

    p=open_with(f"{plain}/{a.key}/",finds,width=390,height=844,agent=AGENT); opened.append(p); check("the phone's page offers it",shown(p,"can-encrypt") and not shown(p,"is-encrypted")); picture(p,"phone_offer")
    p.js("document.querySelector('#can-encrypt a').click()"); check("three steps",p.until("location.pathname.endsWith('/encrypt')&&document.readyState=='complete'") and shown(p,"before") and not shown(p,"after")); picture(p,"steps")
    p.js("document.getElementById('check').click()"); check("it says if the phone doesn't trust it yet",p.until("/didn.t work yet/.test(document.getElementById('news').textContent)") and p.js("location.protocol")=="http:"); picture(p,"steps_failed"); p.stop(); opened.remove(p)

    trust=ssl.create_default_context(cadata=plistlib.loads(a.phone("GET","Phone%20Drop.mobileconfig")[1])["PayloadContent"][0]["PayloadContent"])
    with trust.wrap_socket(socket.create_connection((PHONE,a.port)),server_hostname=name) as s: shape=bytes.fromhex("3059301306072a8648ce3d020106082a8648ce3d030107034200"); own=s.getpeercert(True); at=own.index(shape); own=base64.b64encode(hashlib.sha256(own[at:at+91]).digest()).decode()
    p=open_with(f"{plain}/{a.key}/encrypt",finds,f"--ignore-certificate-errors-spki-list={own}",width=390,height=844,agent=AGENT); opened.append(p); p.js("document.getElementById('check').click()"); check("trusted, it goes on encrypted",p.until(f"location.href=='{there}/{a.key}/encrypt'") and p.until("!document.getElementById('link').hidden"),p.js("location.href"))
    link,new=p.js("document.getElementById('link').getAttribute('href')"),p.js("document.getElementById('open').href"); check("with a new address for the Shortcut",link.startswith("shortcuts://run-shortcut?name=Phone%20Drop") and new.startswith(there) and a.key not in new,(link,new)); picture(p,"works")
    back="document.dispatchEvent(new Event('visibilitychange'))"; p.js(back); time.sleep(.5); check("nothing changes if it wasn't linked",p.js("location.pathname").endswith("/encrypt"))
    q=open_with(new,finds,f"--ignore-certificate-errors-spki-list={own}",width=390,height=844,agent=AGENT); opened.append(q); check("the new page is encrypted",shown(q,"is-encrypted") and not shown(q,"can-encrypt")); picture(q,"phone_encrypted")
    p.js(back); check("then this page goes there too",p.until(f"location.href=='{new}'")); q.js("document.getElementById('text').value='from an encrypted page';document.getElementById('send').click()"); check("and it sends",q.until("/ready to paste/.test(document.getElementById('news').textContent)") and a.items()[0]["text"]=="from an encrypted page")
    check("the laptop's page says so",b.until("/Encrypted · Last here/.test(document.getElementById('phones').textContent)")); picture(b,"laptop_linked")
    b.reply=False; b.js("document.getElementById('encryption').click()"); time.sleep(.5); check("turning it off asks first",a.state()["encryption"] and any("until you link them again" in s for s in b.said) and b.until("document.getElementById('encryption').checked"),b.said)
    b.reply=True; b.js("document.getElementById('encryption').click()"); check("and then it is off",b.until("!document.getElementById('encryption').checked") and not a.state()["encryption"]); picture(b,"laptop_off"); check("no fuss about the phone then",not shown(b,"lost")); a.page("encryption/on"); check("with a new certificate it says what to do",b.until("!document.getElementById('lost').hidden") and "Has to be linked again" in b.js("document.getElementById('phones').textContent")); b.do("Emulation.setDeviceMetricsOverride",width=390,height=844,deviceScaleFactor=1,mobile=True); time.sleep(2.5); check("nothing sticks out on a narrow screen",b.js("document.documentElement.scrollWidth<=innerWidth")); picture(b,"laptop_narrow"); check("no mistakes on the pages",not [s for x in (b,p,q) for s in x.said if s.startswith("ERROR")],[x.said for x in (b,p,q)])
finally:
    for x in opened: x.stop()
    a.stop()
c.done("encryption, by hand")
