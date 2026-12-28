# Gives a HEIC that Windows made what an iPhone writes into its photos: when, where and with what it was taken, and
# how the phone was held.
import struct
from fractions import Fraction
NOTES=b"Apple iOS\0\0\1MM"+bytes(range(200))
def block(orientation):
    R=lambda *x: (5,[(lambda f:(f.numerator,f.denominator))(Fraction(v).limit_denominator(10000)) for v in x]); A=lambda s: (2,s.encode()+b"\0"); S=lambda v: (3,[v]); L=lambda v: (4,[v]); B=lambda b: (7,b)
    camera={0x829A:R(0.008),0x829D:R(1.78),0x8827:S(50),0x9000:B(b"0232"),0x9003:A("2026:12:24 18:30:05"),0x9004:A("2026:12:24 18:30:05"),0x9011:A("+05:30"),0x9291:A("123"),0x927C:B(NOTES),0xA001:S(65535),0xA002:L(4032),0xA003:L(3024),0xA434:A("iPhone 16 back camera 5.96mm f/1.78")}
    place={1:A("N"),2:R(12,58,17.76),3:A("E"),4:R(77,35,40.56),5:(1,b"\0"),6:R(920.5)}
    top={0x10F:A("Apple"),0x110:A("iPhone 16"),0x112:S(orientation),0x11A:R(72),0x11B:R(72),0x128:S(2),0x131:A("26.1"),0x132:A("2026:12:24 18:30:05"),0x8769:L(0),0x8825:L(0)}
    def table(tags,at):
        rows=b""; more=b""; start=at+2+12*len(tags)+4
        for t,(k,v) in sorted(tags.items()):
            d=v if isinstance(v,bytes) else b"".join(struct.pack(">II",*x) if k==5 else struct.pack({3:">H",4:">I"}[k],x) for x in v)
            if len(d)<=4: rows+=struct.pack(">HHI",t,k,len(v))+d.ljust(4,b"\0")
            else: rows+=struct.pack(">HHII",t,k,len(v),start+len(more)); more+=d+b"\0"*(len(d)%2)
        return struct.pack(">H",len(tags))+rows+b"\0\0\0\0"+more
    second=8+len(table(top,8)); third=second+len(table(camera,second)); top[0x8769]=L(second); top[0x8825]=L(third)
    return b"MM\0*"+struct.pack(">I",8)+table(top,8)+table(camera,second)+table(place,third)
def put(heic,orientation):  # the new block goes to the end, and the list of places points there
    d=bytearray(heic); which=d[d.find(b"Exif",d.find(b"iinf"))-4:][:2]; at=d.find(b"iloc")+8; assert d[at:at+2]==b"\x44\0"
    more=2 if d[at-4] else 0; count,=struct.unpack(">H",d[at+2:at+4]); at+=4  # its first version has shorter rows
    for _ in range(count):
        if d[at:at+2]==which: break
        at+=6+more+8*struct.unpack(">H",d[at+4+more:at+6+more])[0]
    else: raise AssertionError("no place for it")
    new=b"\0\0\0\6Exif\0\0"+block(orientation); struct.pack_into(">II",d,at+6+more,len(d)+8,len(new)); return bytes(d)+struct.pack(">I",len(new)+8)+b"mdat"+new
