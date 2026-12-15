// Bakes the modular base kit's pieces for the settlements.
// Run from the repository root: node tools/bake-city-packs.cjs
// Requires Node 22.2 or later and rustc. Reads the bought archive in
// assets/new, writes assets/Cities; `ffe-tools pack-assets` then packs it.
const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { inflateSync, deflateSync, crc32 } = require('node:zlib');
const NEW_ROOT = path.resolve(__dirname, '..', '..', 'ffers-art-source', 'new');

const tar = process.platform === 'win32'
    ? path.join(process.env.SystemRoot, 'System32', 'tar.exe') : 'tar';
const ARCHIVE = 'sci-fi-base-modular-pbr-asset-game-ready.zip';
const MOST_PIECES = 16;

/** One piece as an OBJ with its texture coordinates. */
function writeObj(file, triangles) {
    const lines = [];
    triangles.forEach(({ points, uv }, i) => {
        for (const point of points) lines.push('v ' + point.join(' '));
        for (const at of uv) lines.push('vt ' + at.join(' '));
        lines.push('f ' + [1, 2, 3].map(k => i * 3 + k + '/' + (i * 3 + k)).join(' '));
    });
    fs.writeFileSync(file, lines.join('\n'));
}

/** The RGB texels of an 8-bit RGB or RGBA PNG. */
function readPng(buffer) {
    let at = 8;
    let width, height, channels;
    const data = [];
    while (at < buffer.length) {
        const length = buffer.readUInt32BE(at);
        const type = buffer.toString('ascii', at + 4, at + 8);
        const body = buffer.subarray(at + 8, at + 8 + length);
        if (type === 'IHDR') {
            width = body.readUInt32BE(0);
            height = body.readUInt32BE(4);
            channels = { 2: 3, 6: 4 }[body[9]];
            if (body[8] !== 8 || !channels || body[12]) throw new Error('Unsupported colour map PNG');
        } else if (type === 'IDAT') {
            data.push(body);
        }
        at += length + 12;
    }
    const raw = inflateSync(Buffer.concat(data));
    const stride = width * channels;
    const pixels = Buffer.alloc(stride * height);
    for (let y = 0; y < height; y++) {
        const filter = raw[y * (stride + 1)];
        for (let x = 0; x < stride; x++) {
            const left = x >= channels ? pixels[y * stride + x - channels] : 0;
            const up = y ? pixels[(y - 1) * stride + x] : 0;
            const corner = y && x >= channels ? pixels[(y - 1) * stride + x - channels] : 0;
            const guess = left + up - corner;
            const [a, b, c] = [left, up, corner].map(v => Math.abs(guess - v));
            const predicted = [0, left, up, (left + up) >> 1,
                a <= b && a <= c ? left : b <= c ? up : corner][filter];
            pixels[y * stride + x] = raw[y * (stride + 1) + 1 + x] + predicted;
        }
    }
    const rgb = Buffer.alloc(width * height * 3);
    for (let i = 0; i < width * height; i++) pixels.copy(rgb, i * 3, i * channels, i * channels + 3);
    return { width, height, rgb };
}

/** An 8-bit RGB PNG, each row stored as its difference from the one above. */
function writePng(width, height, rgb) {
    const stride = width * 3;
    const rows = Buffer.alloc((stride + 1) * height);
    for (let y = 0; y < height; y++) {
        rows[y * (stride + 1)] = y ? 2 : 0;
        for (let x = 0; x < stride; x++) {
            rows[y * (stride + 1) + 1 + x] = rgb[y * stride + x] - (y ? rgb[(y - 1) * stride + x] : 0);
        }
    }
    const chunk = (type, body) => {
        const out = Buffer.alloc(body.length + 12);
        out.writeUInt32BE(body.length, 0);
        out.write(type, 4, 'ascii');
        body.copy(out, 8);
        out.writeUInt32BE(crc32(out.subarray(4, 8 + body.length)), 8 + body.length);
        return out;
    };
    const header = Buffer.alloc(13);
    header.writeUInt32BE(width, 0);
    header.writeUInt32BE(height, 4);
    header.set([8, 2], 8);
    return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
        chunk('IHDR', header), chunk('IDAT', deflateSync(rows, { level: 9 })),
        chunk('IEND', Buffer.alloc(0))]);
}

/**
 * The base kit is one mesh laid out on a floor. Its pieces are what stands
 * apart seen from above; each upright one (once, if the kit repeats it) is
 * written as its own model, textured with the colour map and its lights
 * together. These are all the bought models the game draws.
 */
function writeBase(directory, piecesDirectory = directory) {
    const gltf = JSON.parse(fs.readFileSync(path.join(directory, 'lowpoly-modular-sci-fi-base.gltf')));
    const buffers = gltf.buffers.map(b => Buffer.from(b.uri.split(',')[1], 'base64'));
    const reader = (accessor, width, method) => {
        const { bufferView, byteOffset = 0 } = gltf.accessors[accessor];
        const view = gltf.bufferViews[bufferView];
        const start = (view.byteOffset ?? 0) + byteOffset;
        return i => Array.from({ length: width }, (_, k) => buffers[view.buffer][method](start + (i * width + k) * 4));
    };
    const primitive = gltf.meshes[0].primitives[0];
    const position = reader(primitive.attributes.POSITION, 3, 'readFloatLE');
    const texture = reader(primitive.attributes.TEXCOORD_0, 2, 'readFloatLE');
    const index = reader(primitive.indices, 1, 'readUInt32LE');
    // The kit's one mesh is a triangle strip (mode 5): each index after the
    // second makes a triangle with the two before it, every other one turned
    // over, and repeated indices only join the strip's runs.
    if (primitive.mode !== 5) throw new Error('expected the base kit as a triangle strip');
    const indices = Array.from({ length: gltf.accessors[primitive.indices].count }, (_, i) => index(i)[0]);
    const strip = indices.slice(2).map((third, i) => (i % 2
        ? [indices[i + 1], indices[i], third]
        : [indices[i], indices[i + 1], third]));
    const triangles = strip.filter(c => new Set(c).size === 3).map(corners => {
        // OBJ counts v from the bottom of the image, glTF from the top.
        return { points: corners.map(position), uv: corners.map(texture).map(([u, v]) => [u, 1 - v]) };
    });

    const axes = [0, 2];
    const low = axes.map(k => triangles.reduce((m, t) => Math.min(m, ...t.points.map(p => p[k])), Infinity));
    const high = axes.map(k => triangles.reduce((m, t) => Math.max(m, ...t.points.map(p => p[k])), -Infinity));
    const width = 900;
    const scale = (width - 1) / (high[0] - low[0]);
    const height = Math.ceil((high[1] - low[1]) * scale) + 1;
    const drawn = new Uint8Array(width * height);
    for (const { points } of triangles) {
        const at = points.map(p => axes.map((k, i) => (p[k] - low[i]) * scale));
        const area = (at[1][0] - at[0][0]) * (at[2][1] - at[0][1]) - (at[2][0] - at[0][0]) * (at[1][1] - at[0][1]);
        if (Math.abs(area) < 1e-9) continue;
        for (let y = Math.floor(Math.min(...at.map(p => p[1]))); y <= Math.max(...at.map(p => p[1])); y++) {
            for (let x = Math.floor(Math.min(...at.map(p => p[0]))); x <= Math.max(...at.map(p => p[0])); x++) {
                const inside = [0, 1, 2].every(k => {
                    const a = at[(k + 1) % 3];
                    const b = at[(k + 2) % 3];
                    return ((b[0] - a[0]) * (y + 0.5 - a[1]) - (x + 0.5 - a[0]) * (b[1] - a[1])) / area > -0.01;
                });
                // Grown by a texel, so touching parts count as one piece.
                if (!inside) continue;
                for (let dy = -1; dy <= 1; dy++) {
                    for (let dx = -1; dx <= 1; dx++) {
                        if (x + dx >= 0 && x + dx < width && y + dy >= 0 && y + dy < height) {
                            drawn[(y + dy) * width + x + dx] = 1;
                        }
                    }
                }
            }
        }
    }
    const label = new Int32Array(width * height);
    let pieces = 0;
    for (let seed = 0; seed < label.length; seed++) {
        if (!drawn[seed] || label[seed]) continue;
        label[seed] = ++pieces;
        const stack = [seed];
        while (stack.length) {
            const i = stack.pop();
            const x = i % width;
            for (const j of [x ? i - 1 : -1, x < width - 1 ? i + 1 : -1, i - width, i + width]) {
                if (j >= 0 && j < label.length && drawn[j] && !label[j]) {
                    label[j] = pieces;
                    stack.push(j);
                }
            }
        }
    }
    const grouped = new Map();
    for (const triangle of triangles) {
        const [x, y] = axes.map((k, i) => Math.round((triangle.points.reduce((a, p) => a + p[k], 0) / 3 - low[i]) * scale));
        const piece = label[y * width + x];
        if (!piece) continue;
        if (!grouped.has(piece)) grouped.set(piece, []);
        grouped.get(piece).push(triangle);
    }
    const size = piece => [0, 1, 2].map(k => {
        const values = piece.flatMap(t => t.points.map(p => p[k]));
        return values.reduce((a, b) => Math.max(a, b)) - values.reduce((a, b) => Math.min(a, b));
    });
    // The sprawling runs of walkway are too flat to read as buildings.
    const upright = piece => {
        const [x, y, z] = size(piece);
        return y >= 0.45 * Math.max(x, z);
    };
    // The same count of faces filling very nearly the same box, however
    // turned: a repeat.
    const box = piece => {
        const [x, y, z] = size(piece);
        return [y, Math.min(x, z), Math.max(x, z)];
    };
    const repeats = (one, other) => one.length === other.length
        && box(one).every((value, k) => Math.abs(value - box(other)[k]) <= 0.01 * value);
    const chosen = [];
    const candidates = [...grouped.values()].filter(t => t.length >= 180 && upright(t))
        .sort((a, b) => b.length - a.length);
    for (const piece of candidates) {
        if (chosen.length < MOST_PIECES && !chosen.some(kept => repeats(kept, piece))) chosen.push(piece);
    }
    chosen.forEach((piece, number) => {
        writeObj(path.join(piecesDirectory, 'piece' + String(number).padStart(2, '0') + '.obj'), piece);
    });

    if (piecesDirectory !== directory) return chosen.length;

    execFileSync(tar, ['-xf', path.join(directory, 'textures.zip'), '-C', directory]);
    const plate = readPng(fs.readFileSync(path.join(directory, 'textures', 'Scifi_Floors_Diffuse.png')));
    const lights = readPng(fs.readFileSync(path.join(directory, 'textures', 'Scifi_CS_Diffuse_lights.png')));
    if (plate.width !== lights.width || plate.height !== lights.height) throw new Error('base maps differ in size');
    for (let i = 0; i < plate.rgb.length; i++) plate.rgb[i] = Math.max(plate.rgb[i], lights.rgb[i]);
    writeRaw(directory, plate);
}

/** The colour map the Rust baker reads. */
function writeRaw(directory, { width, height, rgb }) {
    const size = Buffer.alloc(8);
    size.writeUInt32LE(width, 0);
    size.writeUInt32LE(height, 4);
    fs.writeFileSync(path.join(directory, 'colour.raw'), Buffer.concat([size, rgb]));
}

function main() {
    fs.mkdirSync('target', { recursive: true });
    // A new, empty directory: nothing is run from inside it.
    const staging = fs.mkdtempSync(path.join('target', 'city-packs-'));
    const kit = path.join(staging, 'kit');
    fs.mkdirSync(kit);
    execFileSync(tar, ['-xf', path.join(NEW_ROOT, ARCHIVE), '-C', kit]);
    writeBase(kit);
    const executable = path.join(staging, process.platform === 'win32' ? 'bake.exe' : 'bake');
    execFileSync('rustc', ['--edition', '2021', '-O', 'tools/bake-city-models.rs', '-o', executable], { stdio: 'inherit' });
    execFileSync(executable, [kit], { stdio: 'inherit' });
    const cities = path.join('assets', 'Cities');
    for (const file of fs.readdirSync(cities).filter(name => name.endsWith('.rgb'))) {
        const raw = path.join(cities, file);
        fs.writeFileSync(raw.replace(/rgb$/, 'png'), writePng(512, 512, fs.readFileSync(raw)));
        fs.rmSync(raw);
    }
}

function exportOriginals() {
    const kit = path.join(NEW_ROOT, 'Originals', 'Cities', 'modular-sci-fi-base');
    const target = path.join('assets', 'Cities', 'buildings');
    const maps = path.join(target, 'textures');
    fs.mkdirSync(maps, { recursive: true });
    const count = writeBase(kit, target);
    const names = [];
    for (let i = 0; i < count; i++) {
        const id = 'piece-' + String(i).padStart(2, '0');
        const folder = path.join(target, id);
        fs.mkdirSync(folder, { recursive: true });
        fs.renameSync(path.join(target, id.replace('-', '') + '.obj'), path.join(folder, 'model.obj'));
        names.push(id);
    }
    const texturePaths = {
        albedo: 'Scifi_Floors_Diffuse.png',
        emissive: 'Scifi_CS_Diffuse_lights.png',
        normal: 'Scifi_CS_Normal.png',
        specular: 'Scifi_CS_Specular_2.png',
    };
    for (const [kind, file] of Object.entries(texturePaths)) {
        fs.copyFileSync(path.join(kit, 'textures', file), path.join(maps, kind + '.png'));
    }
    fs.writeFileSync(path.join(target, 'models.toml'),
        'pieces = ' + JSON.stringify(names) + '\n' +
        Object.keys(texturePaths).map(kind => kind + ' = "textures/' + kind + '.png"').join('\n') + '\n');
    console.log('Exported ' + count + ' building meshes at source detail');
}

if (process.argv[2] === '--export-originals') exportOriginals();
else main();
