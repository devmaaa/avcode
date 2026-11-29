// Regenerate the channel icons with Node, sharp and HarfBuzz's hb-view.
const fs = require('node:fs/promises');
const path = require('node:path');
const {execFileSync} = require('node:child_process');
const sharp = require('sharp');

const colors = {
  graphite: ['#302b3e', '#504b5c', '#34303f', '#272330', '#827d8b'],
  experimental: ['#e2cafa', '#c5a6e7', '#b08ed6', '#9474ba', '#f0dfff'],
};
const names = {graphite:'Graphite', dev:'Dev', experimental:'Experimental'};

const graphiteLighting = `<linearGradient id="ground" x1=".13" y1="0" x2=".70" y2="1">
  <stop stop-color="#453f50"/><stop offset=".43" stop-color="#302b3e"/><stop offset="1" stop-color="#211d2c"/>
</linearGradient>
<radialGradient id="softbox" cx=".02" cy="0" r=".82">
  <stop stop-color="#d1ced7" stop-opacity=".29"/><stop offset=".33" stop-color="#d1ced7" stop-opacity=".12"/>
  <stop offset=".72" stop-color="#d1ced7" stop-opacity=".018"/><stop offset="1" stop-color="#d1ced7" stop-opacity="0"/>
</radialGradient>
<linearGradient id="satin" gradientUnits="userSpaceOnUse" x1="220" y1="5" x2="620" y2="570">
  <stop stop-color="#d3d3d5"/><stop offset=".40" stop-color="#c0c0c0"/><stop offset="1" stop-color="#98989f"/>
</linearGradient>
<filter id="cast-shadow" x="-.1" y="-.1" width="1.2" height="1.25">
  <feGaussianBlur stdDeviation="4.5"/>
</filter>
<filter id="lit-edge" x="-.02" y="-.02" width="1.04" height="1.04">
  <feOffset in="SourceAlpha" dx="1" dy="2.3" result="offset"/>
  <feComposite in="SourceAlpha" in2="offset" operator="out" result="edge"/>
  <feFlood flood-color="#f4f2f5" flood-opacity=".77"/>
  <feComposite in2="edge" operator="in"/>
</filter>\n`;

function draw(name, silhouette, ink) {
  const [bright, mid, dark, low, glint] = colors[name];
  const graphite = name === 'graphite';
  const markLayers = graphite
    ? `<use xlink:href="#av" transform="translate(2 8)" fill="#100e18" opacity=".63" filter="url(#cast-shadow)"/>
<use xlink:href="#av" transform="translate(.7 2.8)" fill="#64646d"/>
<use xlink:href="#av" fill="url(#satin)"/>
<use xlink:href="#av" filter="url(#lit-edge)"/>`
    : '<use xlink:href="#av" fill="'+ink+'"/>';
  const surfaceGradients = graphite ? graphiteLighting :
    '<linearGradient id="ground" x1=".13" y1="0" x2=".83" y2="1"><stop stop-color="'+bright+'"/><stop offset=".31" stop-color="'+mid+'"/><stop offset=".72" stop-color="'+dark+'"/><stop offset="1" stop-color="'+low+'"/></linearGradient>\n'+
    '<radialGradient id="softbox" cx="0" cy=".03" r=".92"><stop stop-color="'+glint+'" stop-opacity=".23"/><stop offset=".58" stop-color="'+glint+'" stop-opacity="0"/></radialGradient>\n';
  const surfaceTexture = '<use xlink:href="#tile" fill="url(#softbox)"/><rect x="98" y="102" width="828" height="821" filter="url(#grain)" opacity="'+(graphite ? '.015' : '.042')+'"/>';
  const innerRim = graphite
    ? '<g transform="translate(512 512) scale(.982) translate(-512 -512)" fill="none"><use xlink:href="#tile" stroke="#55565c" stroke-width="11" opacity=".32"/><use xlink:href="#tile" stroke="#595a60" stroke-width="4" opacity=".72"/><use xlink:href="#tile" stroke="url(#rim-light)" stroke-width="4"/></g>'
    : '';
  return '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 1024 1024" width="1024" height="1024" role="img">\n'+
  '<title>AV — '+names[name]+'</title>\n'+
  '<defs>\n'+
  '<path id="tile" d="M318 104H706C853 104 923 174 923 321V703C923 850 853 920 706 920H318C171 920 101 850 101 703V321C101 174 171 104 318 104Z"/>\n'+
  '<path id="av" fill-rule="evenodd" clip-rule="evenodd" d="'+silhouette+'"/>\n'+
  '<clipPath id="in-tile"><use xlink:href="#tile"/></clipPath>\n'+
  surfaceGradients+
  '<radialGradient id="rim-light" cx=".15" cy=".045" r=".61"><stop stop-color="#faf8f4" stop-opacity=".95"/><stop offset=".39" stop-color="'+glint+'" stop-opacity=".5"/><stop offset="1" stop-color="'+glint+'" stop-opacity="0"/></radialGradient>\n'+
  '<linearGradient id="lip" x1=".05" y1=".02" x2=".86" y2="1"><stop stop-color="'+glint+'"/><stop offset=".19" stop-color="'+mid+'"/><stop offset=".52" stop-color="'+low+'"/><stop offset=".78" stop-color="'+dark+'"/><stop offset="1" stop-color="'+glint+'" stop-opacity=".58"/></linearGradient>\n'+
  '<filter id="grain" x="0" y="0" width="1" height="1"><feTurbulence type="fractalNoise" baseFrequency=".64" numOctaves="2" seed="8" stitchTiles="stitch"/><feColorMatrix type="saturate" values="0"/></filter>\n'+
  '</defs>\n'+
  '<use xlink:href="#tile" transform="translate(0 1.5)" fill="#090a0d" opacity=".42"/><use xlink:href="#tile" fill="url(#ground)"/>\n'+
  '<g clip-path="url(#in-tile)">'+surfaceTexture+'<use xlink:href="#tile" fill="none" stroke="#0b0b12" stroke-opacity=".33" stroke-width="13"/><use xlink:href="#tile" fill="none" stroke="url(#lip)" stroke-width="9"/><use xlink:href="#tile" fill="none" stroke="url(#rim-light)" stroke-width="3.8"/>'+innerRim+'</g>\n'+
  '<g transform="translate(176 329) scale(.761)">\n'+
  markLayers+'\n'+
  '</g></svg>\n';
}

const badgePalette = {
  dev: {word:'DEV', face:'#c8e6bd', edge:'#dff2d7', ink:'#242d2d'},
  experimental: {word:'EXP', face:'#e4d5f4', edge:'#f2e9fa', ink:'#3b2750'},
};

function lettering(word, ink) {
  const font = path.join(__dirname, 'AVCodeDisplay-Medium.ttf');
  const svg = execFileSync('hb-view', [font, word, '--font-size=100', '--ink', '--margin=0',
    '--background=none', '--foreground='+ink.slice(1), '--output-format=svg'], {encoding:'utf8'});
  const [,width,height] = svg.match(/viewBox="0 0 ([\d.]+) ([\d.]+)"/);
  const shapes = svg.slice(svg.indexOf('<defs>'), svg.lastIndexOf('</svg>'))
    .replaceAll('<path d=', '<path stroke="'+ink+'" stroke-width="1.8" stroke-linejoin="round" d=');
  return {width:Number(width), height:Number(height), shapes};
}

function badgeArtwork(size, palette, label) {
  // The midpoint of the V terminal is (773,329) on the 1024 px master.
  const centerX = size * 773 / 1024;
  const bottom = Math.floor(size * 329 / 1024) - Math.max(1,Math.round(size * .018));
  if(size <= 24){
    const width = size === 16 ? 2 : 3;
    const height = size === 16 ? 1 : 1.5;
    return `<rect x="${Math.round(centerX-width/2)}" y="${bottom-height}" width="${width}" height="${height}" rx="${height/2}" fill="${palette.face}"/>`;
  }
  const compact = size <= 64;
  const height = compact ? Math.max(4,Math.round(.11 * size)) : Math.round(.064 * size);
  const cap = compact ? Math.max(3, Math.round(height * .65)) : height * .54;
  const padding = height * (compact ? .48 : .72);
  const scale = Math.min(cap / label.height,(size * .15 - padding) / label.width);
  const wordWidth = label.width * scale;
  const width = Math.round(wordWidth + padding);
  const left = Math.round(centerX-width/2);
  const top = bottom-height;
  return `<g transform="translate(${left} ${top})">
    <rect width="${width}" height="${height}" rx="${height*.32}" fill="${palette.face}" stroke="${palette.edge}" stroke-width="${height*.015}"/>
    <g transform="translate(${(width-wordWidth)/2} ${(height-label.height*scale)/2}) scale(${scale})">${label.shapes}</g>
  </g>`;
}

function icns(pngs) {
  const entries=[['icp4',16],['ic11',32],['icp5',32],['ic12',64],['ic07',128],
                 ['ic13',256],['ic08',256],['ic14',512],['ic09',512],['ic10',1024]];
  const chunks=entries.map(([type,size])=>{
    const png=pngs.get(size), header=Buffer.alloc(8);
    header.write(type);header.writeUInt32BE(png.length+8,4);
    return Buffer.concat([header,png]);
  });
  const payload=Buffer.concat(chunks), header=Buffer.alloc(8);
  header.write('icns');header.writeUInt32BE(payload.length+8,4);
  return Buffer.concat([header,payload]);
}

function ico(pngs) {
  const sizes=[16,24,32,48,64,128,256];
  const header=Buffer.alloc(6+sizes.length*16);
  header.writeUInt16LE(1,2);header.writeUInt16LE(sizes.length,4);
  let offset=header.length;
  for(const [i,size] of sizes.entries()){
    const index=6+16*i, png=pngs.get(size);
    header[index]=header[index+1]=size%256;
    header.writeUInt16LE(1,index+4);header.writeUInt16LE(32,index+6);
    header.writeUInt32LE(png.length,index+8);header.writeUInt32LE(offset,index+12);
    offset+=png.length;
  }
  return Buffer.concat([header,...sizes.map(size=>pngs.get(size))]);
}

// Sampled tones span the tile shadow, tile face, rim and the milk-glass AV.
// Each ramp grades the same render, including its refraction and contact shadow.
const glassTones = [0, 35, 55, 95, 144, 194, 255];
const macGlassColors = {
  experimental: ['#251334','#4b3267','#694789','#946cb2','#b6a1cd','#e5ddee','#fcf8ff'],
};

async function gradeGlass(master, palette) {
  const stops = palette.map(hex => [1,3,5].map(i => parseInt(hex.slice(i,i+2),16)));
  const ramp = Array.from({length:256}, (_,tone) => {
    const hi = glassTones.findIndex((value,index) => index > 0 && value >= tone);
    const lo = hi-1;
    const t = (tone-glassTones[lo])/(glassTones[hi]-glassTones[lo]);
    return stops[lo].map((value,c) => Math.round(value + t*(stops[hi][c]-value)));
  });
  const {data,info} = await sharp(master).ensureAlpha().raw().toBuffer({resolveWithObject:true});
  for(let i=0; i<data.length; i+=4){
    if(data[i+3] === 0) continue;
    const tone = Math.round(.2126*data[i] + .7152*data[i+1] + .0722*data[i+2]);
    const [red,green,blue] = ramp[tone];
    data[i]=red; data[i+1]=green; data[i+2]=blue;
  }
  return sharp(data,{raw:{width:info.width,height:info.height,channels:4}}).png({compressionLevel:9}).toBuffer();
}

async function drawDevBlueprint(master, folder) {
  const {data,info} = await sharp(master).ensureAlpha().raw().toBuffer({resolveWithObject:true});
  const guides = await sharp(path.join(folder,'blueprint.svg')).resize(info.width,info.height)
    .ensureAlpha().raw().toBuffer();
  for(let i=0; i<data.length; i+=4){
    if(data[i+3] === 0) continue;
    const [r,g,b] = [data[i],data[i+1],data[i+2]];
    const light = .2126*r + .7152*g + .0722*b;
    // The dark backing and translucent edges admit ink. The milky face masks it.
    const backing = Math.max(0,Math.min(1,(130-light)/33));
    if(!backing) continue;
    const blue = [r*.49, g*1.05+7, b*1.22+11];
    const stroke = guides[i+3]/255;
    for(let c=0;c<3;c++){
      const plate = blue[c] + stroke*(guides[i+c]-blue[c]);
      data[i+c] = Math.round(data[i+c] + backing*(plate-data[i+c]));
    }
  }
  return sharp(data,{raw:{width:info.width,height:info.height,channels:4}}).png({compressionLevel:9}).toBuffer();
}

async function renderFrames(full, badge) {
  const pngs = new Map();
  for(const size of [16,24,32,48,64,128,256,512,1024]){
    if(!badge && size === 1024){
      pngs.set(size,full);
      continue;
    }
    const frame = sharp(full).resize(size,size);
    if(badge){
      const artwork = badgeArtwork(size,badge.palette,size <= 64 ? badge.initial : badge.label);
      const overlay = `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="${size}" height="${size}">${artwork}</svg>`;
      frame.composite([{input:Buffer.from(overlay)}]);
    }
    pngs.set(size,await frame.png({compressionLevel:9}).toBuffer());
  }
  return pngs;
}

async function writeComparison(file, channels, platform) {
  const cell = 280;
  const width = cell * channels.length;
  const labels = [];
  const layers = [];
  for(const [index,channel] of channels.entries()){
    const x = cell * (index+.5);
    labels.push(`<text x="${x}" y="282">${names[channel.name]}</text>`);
    const frames = channel[platform];
    layers.push({input:frames.get(256),left:x-128,top:4}, {input:frames.get(32),left:x-16,top:296});
  }
  const sheet = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="348">
    <rect width="100%" height="100%" fill="#f1efed"/>
    <g text-anchor="middle" font-family="Helvetica Neue, Helvetica, sans-serif" font-size="20" fill="#36323b">${labels.join('')}</g>
  </svg>`;
  await sharp(Buffer.from(sheet)).composite(layers).png({compressionLevel:9}).toFile(path.join(__dirname,file));
}

async function main() {
  const source=await fs.readFile(path.join(__dirname,'mark.svg'),'utf8');
  const silhouette=source.match(/<path\b[^>]*\sd="([^"]+)"/s)[1].trim().replace(/\s+/g,' ');
  const ink=source.match(/<svg\b[^>]*\scolor="(#[0-9a-f]{6})"/i)[1];
  const glassMaster = await fs.readFile(path.join(__dirname,'icons/dev/liquid-glass-master.png'));
  const channels = [];
  for(const name of Object.keys(names)){
    const folder=path.join(__dirname,'icons',name);
    await fs.mkdir(folder,{recursive:true});
    const svg = name === 'dev' ? null : draw(name,silhouette,ink);
    const input = svg ? Buffer.from(svg) : await drawDevBlueprint(glassMaster,folder);
    const full = await sharp(input).resize(1024,1024).png({compressionLevel:9}).toBuffer();
    const palette = badgePalette[name];
    const badge = palette && {
      palette,
      label: lettering(palette.word,palette.ink),
      initial: lettering(palette.word[0],palette.ink),
    };
    const pngs = await renderFrames(full,badge);
    let macFrames = pngs;
    if(svg){
      const ramp = macGlassColors[name];
      const macBase = ramp ? await gradeGlass(glassMaster,ramp) : glassMaster;
      macFrames = await renderFrames(macBase,badge);
    }
    const files = [['png',pngs.get(1024)],['icns',icns(macFrames)],['ico',ico(pngs)]];
    await fs.writeFile(path.join(folder,'app-icon-macos.png'),macFrames.get(1024));
    channels.push({name, mac:macFrames, windows:pngs});
    if(svg){
      const artwork = badge ? badgeArtwork(1024,palette,badge.label) : '';
      files.push(['svg',svg.replace('</svg>',artwork+'</svg>')]);
    }
    await Promise.all(files.map(
      ([extension,data])=>fs.writeFile(path.join(folder,'app-icon.'+extension),data)));
  }
  await Promise.all([
    writeComparison('icons/macos-comparison.png',channels,'mac'),
    writeComparison('icons/windows-comparison.png',channels,'windows'),
  ]);
}
main().catch(error=>{console.error(error);process.exitCode=1;});
