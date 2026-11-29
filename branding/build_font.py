"""Build AV Code Display. Requires fonttools and skia-pathops."""
from pathlib import Path
from xml.etree import ElementTree as ET

import pathops
from fontTools import agl
from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.svgLib.path import parse_path

HERE = Path(__file__).resolve().parent
OUT = HERE / 'AVCodeDisplay-Medium.ttf'

# Draw down from the cap line. Baseline is 100, x-height 71.
def shape(svg):
    p = pathops.Path()
    parse_path(svg,p.getPen())
    p.fillType = pathops.FillType.EVEN_ODD
    return pathops.simplify(p)

def line(svg, width=16):
    p = pathops.Path()
    parse_path(svg,p.getPen())
    p.stroke(width,pathops.LineCap.BUTT_CAP,pathops.LineJoin.MITER_JOIN,2.2)
    p.convertConicsToQuads(.06)
    return pathops.simplify(p)

def union(*parts):
    p = parts[0]
    for other in parts[1:]:
        p = pathops.op(p,other,pathops.PathOp.UNION)
    return p

def rect(x,y,w,h):
    return shape(f'M{x} {y}h{w}v{h}h{-w}Z')

def scale(p,x=1,y=1,dx=0,dy=0):
    return p.transform(x,0,0,y,dx,dy)

def ellipse(x,y,w,h):
    rx,ry=w/2,h/2
    return shape(f'M{x+rx} {y}a{rx} {ry} 0 1 1 0 {h}a{rx} {ry} 0 1 1 0 {-h}Z')

def oval(w,h,top,wx,wy):
    return pathops.op(ellipse(0,top,w,h),ellipse(wx,top+wy,w-2*wx,h-2*wy),pathops.PathOp.DIFFERENCE)

upper = {
    'C':shape('M91 14L79 26C72 19 63 15 52 15C31 15 17.5 30 17.5 50S31 85 52 85C63 85 72 81 79 74L92 86C82 96 68 102 52 102C21 102 0 80 0 50S21 -2 52 -2C68 -2 82 4 91 14Z'),
    'O':oval(105,104,-2,17.5,16.5),
    'D':shape('M0 0H42C76 0 96 20 96 50S76 100 42 100H0Z M17.5 15.5V84.5H41C65 84.5 78 71.5 78 50S65 15.5 41 15.5Z'),
    'E':shape('M0 0H72.5V15.5H17.5V41.5H66.5V57H17.5V84.5H75V100H0Z'),
    'A':shape('M0 100L44 0H61L105 100H86L76 76H28L18 100Z M34.5 61H69.5L52 19Z'),
    'V':shape('M0 0H19L52 79L85 0H104L60 100H43Z'),
    'B':shape('M0 0H45C67 0 80 9 80 26Q80 42 67 47Q86 53 86 72C86 91 72 100 47 100H0Z M17.5 15V41H43Q62 41 62 28Q62 15 43 15Z M17.5 55.5V85H46Q68 85 68 70Q68 55.5 46 55.5Z'),
    'F':shape('M0 0H72V15.5H17.5V44H66V59.5H17.5V100H0Z'),
    'H':union(rect(0,0,17.5,100),rect(70,0,17.5,100),rect(15,41,58,16)),
    'I':rect(0,0,17.5,100),
    'J':shape('M45 0H62.5V68Q62.5 102 31 102Q11 102 0 87L12 76Q19 85 30 85Q45 85 45 67Z'),
    'K':union(rect(0,0,17.5,100),shape('M11 55L64 0H87L44 45L90 100H67L32 57L15 74Z')),
    'L':shape('M0 0H17.5V84H70V100H0Z'),
    'M':shape('M0 100V0H18L53 65L88 0H106V100H89V31L59 85H47L17 31V100Z'),
    'N':shape('M0 100V0H16L73 71V0H90V100H74L17 29V100Z'),
    'P':shape('M0 0H40C67 0 82 12 82 34S67 68 40 68H17.5V100H0Z M17.5 15.5V52.5H40Q64 52.5 64 34Q64 15.5 40 15.5Z'),
    'S':shape('M79 12L70 25Q58 15 39 15Q20 15 20 27Q20 36 39 40L52 43Q83 50 83 72Q83 102 41 102Q15 102 0 88L9 74Q24 86 42 86Q65 86 65 73Q65 63 46 59L33 56Q2 49 2 28Q2 -2 40 -2Q63 -2 79 12Z'),
    'T':shape('M0 0H86V16H52V100H34V16H0Z'),
    'U':shape('M0 0H17.5V58Q17.5 85 43 85Q68.5 85 68.5 58V0H86V59Q86 102 43 102Q0 102 0 59Z'),
    'W':shape('M0 0H18L42 74L65 7H81L105 74L128 0H147L114 100H97L73 33L50 100H33Z'),
    'X':shape('M0 0H21L48 36L75 0H96L59 49L98 100H76L48 62L20 100H0L37 49Z'),
    'Y':shape('M0 0H21L49 44L77 0H98L58 61V100H40V61Z'),
    'Z':shape('M0 0H83V13L26 84H85V100H0V87L57 16H0Z'),
}
upper['G'] = shape('M93 14L81 26Q69 15 53 15C32 15 18 30 18 50S32 85 53 85Q67 85 77 79V60H52V45H94V87Q78 102 52 102C21 102 0 80 0 50S22 -2 53 -2Q77 -2 93 14Z')
upper['Q'] = union(upper['O'],shape('M58 73H78L106 103L92 111Z'))
upper['R'] = union(upper['P'],shape('M40 61H61L89 100H68Z'))

lower = {
    'o':oval(77,75,27,16,15),
    'c':shape('M69 40L57 50Q50 42 39 42C25 42 16 51 16 64.5S25 87 39 87Q50 87 57 78L70 88Q59 102 39 102C16 102 0 86 0 64.5S16 27 39 27Q59 27 69 40Z'),
    'd':shape('M62 -2H78V100H62.5V90Q53 102 36 102C15 102 0 86 0 64.5S15 27 36 27Q52 27 62 38Z M39 42C25 42 16.5 51.5 16.5 64.5S25 87 39 87C53 87 62 77.5 62 64.5S53 42 39 42Z'),
    'e':shape('M75 69H16.5Q19 87 40 87Q54 87 62 78L72 88Q60 102 39.5 102C16 102 0 86 0 64.5S15 27 38 27C61 27 76 42 76 63Q76 67 75 69Z M16.5 57.5H59Q56 41.5 38 41.5Q20 41.5 16.5 57.5Z'),
    'a':shape('M4 40Q17 27 38 27Q70 27 70 57V100H55V91Q46 102 29 102Q0 102 0 80Q0 57 33 57H54Q54 41 37 41Q21 41 12 50Z M54 68H33Q16 68 16 79Q16 89 31 89Q45 89 54 78Z'),
    'n':shape('M0 29H15.5V39Q25 27 41 27Q71 27 71 58V100H54.5V60Q54.5 42 38 42Q16.5 42 16.5 64V100H0Z'),
    'r':shape('M0 29H15.5V41Q24 27 44 27H47V44H43Q16.5 44 16.5 68V100H0Z'),
    'l':rect(0,-2,16.5,102),
    'i':union(rect(1,29,16,71),ellipse(0,0,18,18)),
    'j':union(ellipse(12,0,18,18),shape('M13 29H29V99Q29 126 5 126H0V111H4Q13 111 13 99Z')),
    'f':shape('M12 100V43H0V29H12V22Q12 -3 38 -3Q46 -3 51 0L48 14Q44 12 40 12Q28 12 28 24V29H48V43H28V100Z'),
    't':shape('M13 10H29V29H50V43H29V75Q29 87 41 87Q46 87 49 85L53 98Q46 102 36 102Q13 102 13 78V43H0V29H13Z'),
    'v':shape('M0 29H18L41 82L64 29H82L49 100H32Z'),
}
lower['b']=scale(lower['d'],-1,1,78,0)
lower['p']=scale(lower['d'],-1,-1,78,127)
lower['q']=scale(lower['d'],1,-1,0,127)
lower['g']=shape('M61 29H77V90Q77 128 39 128Q18 128 6 119L13 106Q24 114 39 114Q61 114 61 94V87Q51 97 36 97C15 97 0 83 0 62S15 27 36 27Q52 27 61 38Z M39 41C25 41 16.5 50 16.5 62S25 83 39 83C52 83 61 74 61 62S52 41 39 41Z')
lower['h']=union(lower['n'],rect(0,-2,16.5,48))
lower['u']=scale(lower['n'],-1,-1,71,129)
lower['m']=union(scale(lower['n'],.89),scale(lower['n'],.89,1,49,0))
lower['k']=union(lower['l'],shape('M10 65L47 29H69L38 59L73 100H52L26 69L15 79Z'))
lower['s']=scale(upper['S'],.77,.72,0,28.5)
lower['w']=scale(upper['W'],.78,.71,0,29)
lower['x']=scale(upper['X'],.80,.71,0,29)
lower['y']=shape('M0 29H18L40 81L62 29H80L47 105Q38 127 17 127Q9 127 4 125L8 111Q12 113 17 113Q27 113 32 100Z')
lower['z']=scale(upper['Z'],.82,.71,0,29)

digits = {
 '0':oval(80,104,-2,17,16),
 '1':shape('M0 17L25 0H40V84H59V100H3V84H23V23L8 33Z'),
 '2':shape('M0 23Q11 -2 38 -2Q71 -2 71 26Q71 42 51 59L22 84H74V100H0V86L40 51Q54 38 54 28Q54 14 38 14Q22 14 15 30Z'),
 '3':shape('M0 15Q14 -2 37 -2Q70 -2 70 25Q70 40 55 47Q75 52 75 72Q75 102 38 102Q14 102 0 85L12 73Q22 86 38 86Q58 86 58 71Q58 57 37 57H26V42H36Q53 42 53 28Q53 14 37 14Q24 14 12 26Z'),
 '4':shape('M0 64L47 0H65V63H79V78H65V100H48V78H0Z M19 63H48V23Z'),
 '5':shape('M5 0H68V16H21L19 43Q28 38 40 38Q73 38 73 68Q73 102 37 102Q12 102 0 86L12 74Q22 86 37 86Q56 86 56 69Q56 53 38 53Q26 53 17 61L3 56Z'),
 '6':shape('M68 12L57 25Q50 14 37 14Q17 14 17 46Q26 36 43 36Q73 36 73 67Q73 102 38 102Q0 102 0 53V48Q0 -2 37 -2Q57 -2 68 12Z M18 68Q18 87 38 87Q57 87 57 68Q57 51 39 51Q19 51 18 68Z'),
 '7':shape('M0 0H76V13L33 100H14L56 16H0Z'),
 '8':shape('M38 -2Q70 -2 70 25Q70 40 56 47Q74 54 74 72Q74 102 38 102Q1 102 1 72Q1 54 19 47Q5 40 5 25Q5 -2 38 -2Z M21 26Q21 40 38 40Q54 40 54 26Q54 12 38 12Q21 12 21 26Z M18 70Q18 87 38 87Q57 87 57 70Q57 54 38 54Q18 54 18 70Z')
}
digits['9']=scale(digits['6'],-1,-1,73,100)

def dot(x,y):
    return ellipse(x,y,16,16)

punct = {
 '.':dot(0,85), ',':shape('M5 84H21L12 113H0Z'), ':':union(dot(0,33),dot(0,85)),
 ';':union(dot(4,33),shape('M5 84H21L12 113H0Z')),
 '!':union(shape('M0 0H19L16 72H3Z'),dot(1.5,85)),
 '?':union(shape('M0 19Q10 -2 35 -2Q64 -2 64 24Q64 39 46 51Q35 58 35 70H20V65Q20 52 35 41Q47 32 47 25Q47 13 34 13Q21 13 14 27Z'),dot(19.5,85)),
 '-':rect(0,53,44,11),'_':rect(0,105,72,11),
 '=':union(rect(0,36,62,11),rect(0,62,62,11)),
 '+':union(rect(0,49,63,12),rect(25.5,24,12,62)),
 '/':shape('M0 106L45 -5H59L14 106Z'),"'":shape('M3 0H18L12 28H0Z'),
 '(':line('M31 -6Q7 15 7 51Q7 88 31 111',11),
 '[':shape('M0 -5H29V6H12V103H29V114H0Z'),
 '{':line('M37 -3H30Q17 -3 17 13V31Q17 48 4 53Q17 58 17 74V94Q17 109 31 109H37',11),
 '<':line('M50 24L7 53L50 82',12),'|':rect(0,-6,11,120),
 '^':line('M4 39L28 8L52 39',10),'~':line('M2 61Q15 39 32 52Q49 66 63 46',10),
 '*':union(line('M26 1V44',9),line('M4 12L48 34',9),line('M48 12L4 34',9)),
 '#':union(line('M23 7L10 96M51 7L38 96',10),rect(0,32,64,10),rect(0,60,64,10)),
 '$':union(scale(upper['S'],.86,.89,0,5),rect(31,-6,8,115)),
 '%':union(oval(34,38,1,8,8),scale(oval(34,38,1,8,8),1,1,46,60),line('M10 101L70 -1',9)),
 '&':shape('M65 22Q65 37 47 48L42 51L61 70L72 53H89L72 81L92 100H70L62 92Q49 102 32 102Q0 102 0 75Q0 58 21 46Q10 34 10 22Q10 -2 38 -2Q65 -2 65 22Z M26 22Q26 30 34 38Q49 30 49 22Q49 12 38 12Q26 12 26 22Z M31 57Q16 66 16 74Q16 87 33 87Q43 87 51 80Z'),
 '@':union(oval(111,105,0,9,9),scale(lower['a'],.73,.71,26,9),line('M75 35V64Q75 79 91 75',7)),
 '\x60':shape('M0 -1H15L25 15H14Z'),
}
for left,right in [('(',')'),('[',']'),('{','}'),('<','>'),('/','\\')]:
    punct[right]=scale(punct[left],-1)
punct['"']=union(punct["'"],scale(punct["'"],1,1,23))
punct.update({'–':rect(0,53,62,11),'—':rect(0,53,95,11),'·':dot(0,48),
              '…':union(dot(0,85),dot(27,85),dot(54,85)),'’':punct["'"]})
punct['‘']=scale(punct['’'],-1,-1,18,28)
for single,double in [('‘','“'),('’','”')]:
    punct[double]=union(punct[single],scale(punct[single],1,1,23))
punct['«']=union(scale(punct['<'],.55,.63,0,23),scale(punct['<'],.55,.63,21,23))
punct['»']=scale(punct['«'],-1)

cyr={c:upper[a] for c,a in zip('АВЕКМНОРСТХ','ABEKMHOPCTX')}
cyr['Б']=shape('M0 0H72V15.5H17.5V39H47Q82 39 82 69Q82 100 47 100H0Z M17.5 54V85H45Q65 85 65 69.5Q65 54 45 54Z')
cyr['Г']=shape('M0 0H73V16H17.5V100H0Z')
cyr['Д']=shape('M10 84Q24 59 26 0H91V84H105V118H89V100H17V118H0V84Z M28 84H74V16H42Q39 59 28 84Z')
cyr['Ё']=union(upper['E'],dot(12,-25),dot(47,-25))
cyr['Ж']=union(rect(54,0,17,100),shape('M0 0H21L55 43H64V58H54L19 100H0L41 50Z'),shape('M108 0H130L88 50L131 100H110L75 58H65V43H75Z'))
cyr['З']=digits['3']
cyr['И']=scale(upper['N'],-1,1,90,0)
breve=line('M25 -21Q43 -5 62 -21',9)
cyr['Й']=union(cyr['И'],breve)
cyr['Л']=shape('M0 85Q14 85 18 63L33 0H93V100H76V16H47L35 68Q28 102 1 102Z')
cyr['П']=shape('M0 100V0H88V100H70.5V16H17.5V100Z')
cyr['У']=shape('M0 0H20L51 55L77 0H97L58 81Q48 102 27 102H17V86H25Q38 86 42 71Z')
cyr['Ф']=union(oval(111,74,13,17,15),rect(47,-3,17,106))
cyr['Ц']=union(rect(0,0,17.5,100),rect(69,0,17.5,100),rect(0,84,100,16),rect(84,88,16,30))
cyr['Ч']=shape('M0 0H17.5V26Q17.5 48 39 48H65V0H82.5V100H65V64H37Q0 64 0 29Z')
cyr['Ш']=union(rect(0,0,17.5,100),rect(44,0,17.5,100),rect(88,0,17.5,100),rect(0,84,105,16))
cyr['Щ']=union(cyr['Ш'],rect(101,84,17,34))
cyr['Ь']=shape('M0 0H17.5V39H46Q82 39 82 69Q82 100 46 100H0Z M17.5 54V85H44Q65 85 65 69.5Q65 54 44 54Z')
cyr['Ъ']=union(scale(cyr['Ь'],1,1,17),rect(0,0,33,16))
cyr['Ы']=union(cyr['Ь'],rect(94,0,17.5,100))
cyr['Э']=union(scale(upper['C'],-1,1,92,0),rect(38,43,45,15))
cyr['Ю']=union(rect(0,0,17.5,100),rect(14,43,33,15),scale(upper['O'],.88,1,37))
cyr['Я']=scale(upper['R'],-1,1,89)
for c,a in zip('аеорсух','aeopcyx'):
    cyr[c]=lower[a]
for c in 'вгджзиклмнптцчшщъыьэюя':
    cyr[c]=scale(cyr[c.upper()],.81,.71,0,29)
cyr['й']=union(cyr['и'],scale(breve,.8,.86,2,25))
cyr['ё']=union(lower['e'],dot(11,2),dot(45,2))
cyr['б']=union(lower['o'],shape('M0 66V45Q0 18 26 10L47 4Q57 2 63 -2L70 11Q63 17 51 20L31 25Q14 30 13 46Z'))
cyr['ф']=union(scale(lower['o'],.82),scale(lower['o'],.82,1,49),rect(48,-2,16,129))
cyr['т']=shape('M0 29H75V43H45V100H29V43H0Z')

def build():
    chars={**upper,**lower,**digits,**punct,**cyr}
    assert set(map(chr,range(33,127)))<=chars.keys()
    assert set('Ёё'+''.join(map(chr,range(0x410,0x450))))<=chars.keys()
    cmap={ord(c):agl.UV2AGL.get(ord(c),f'uni{ord(c):04X}') for c in chars}
    shapes={cmap[ord(c)]:p for c,p in chars.items()}
    cmap.update({32:'space',160:'uni00A0'})
    mark=ET.parse(HERE/'mark.svg').find('{http://www.w3.org/2000/svg}path')
    shapes['A_V']=scale(shape(mark.attrib['d']),100/493,100/493)
    shapes['.notdef']=shape('M0 0H60V100H0Z M9 9V91H51V9Z')
    order=['.notdef','space','uni00A0']+sorted(set(shapes)-{'.notdef'})
    glyphs,metrics={},{}
    for name in order:
        pen=TTGlyphPen(None)
        if name in shapes:
            p=shapes[name]; xmin,_,xmax,_=p.bounds
            side=5 if name in ('A','V','W','Y','A_V') else 6
            if name in ('i','I','l'): side=8
            upright=p.transform(7,0,0,-7,(side-xmin)*7,700)
            pathops.simplify(upright,clockwise=True).draw(Cu2QuPen(pen,max_err=.42))
            metrics[name]=(round((2*side+xmax-xmin)*7),round(side*7))
        else:
            metrics[name]=(245,0)
        glyphs[name]=pen.glyph()
    fb=FontBuilder(1000,isTTF=True)
    fb.setupGlyphOrder(order);fb.setupCharacterMap(cmap);fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics(metrics);fb.setupHorizontalHeader(ascent=900,descent=-245,lineGap=0)
    fb.setupNameTable({'familyName':'AV Code Display','styleName':'Medium','fullName':'AV Code Display Medium',
                       'psName':'AVCodeDisplay-Medium','uniqueFontIdentifier':'AV Code Display Medium 1.000',
                       'version':'Version 1.000','manufacturer':'AV Code'})
    fb.setupOS2(version=4,usWeightClass=500,sCapHeight=700,sxHeight=497,sTypoAscender=900,
                sTypoDescender=-245,sTypoLineGap=0,usWinAscent=900,usWinDescent=245,fsSelection=0x80)
    fb.setupPost();fb.setupMaxp()
    addOpenTypeFeaturesFromString(fb.font,'''
languagesystem DFLT dflt;
languagesystem latn dflt;
languagesystem cyrl dflt;
feature liga {sub A V by A_V;} liga;
@round = [a c d e g o q];
feature kern {
 pos C O -24; pos O D 54; pos D E 50;
 pos A V -72; pos V A -72; pos V @round -45; pos T @round -52; pos Y @round -56;
 pos A T -36; pos A Y -49; pos L V -55; pos L T -50; pos P A -55; pos r period -30;
} kern;
''')
    fb.save(OUT)

if __name__=='__main__':
    build()
