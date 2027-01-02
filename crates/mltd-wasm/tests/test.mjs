// Tests of the jco output of the component, with the test assets of the repository.
//
// Usage: node crates/mltd-wasm/tests/test.mjs <jco output dir> <test assets dir>

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import zlib from "node:zlib";

const [pkgDir, assets] = process.argv.slice(2).map((p) => path.resolve(p));
const moduleUrl = pathToFileURL(path.join(pkgDir, "mltd_wasm.js")).href;
const { text, manifest, unity, audio } = await import(moduleUrl);
// a module with a different URL is a different component instance
const other = await import(`${moduleUrl}?other`);
const read = (name) => fs.readFileSync(path.join(assets, name));

// a WIT result error is thrown as an Error whose payload is the error record
const throwsKind = (kind, f) =>
	assert.throws(f, ({ payload }) => {
		assert.equal(payload?.kind, kind, payload?.message);
		assert.ok(payload.message.length > 0);
		return true;
	});

const loadBundle = (name) => unity.Bundle.load(read(name), undefined);

const find = (bundle, name, cls) => {
	const object = bundle
		.objects()
		.find((o) => o.name === name && o.class === cls);
	assert.ok(object, `no ${cls} ${name}`);
	return object;
};

// decodes an 8-bit RGBA PNG file without interlace
const decodePng = (data) => {
	const png = Buffer.from(data);
	assert.equal(png.subarray(0, 8).toString("latin1"), "\x89PNG\r\n\x1a\n");
	const [width, height] = [png.readUInt32BE(16), png.readUInt32BE(20)];
	assert.deepEqual([...png.subarray(24, 29)], [8, 6, 0, 0, 0]);

	const idat = [];
	for (let pos = 8; pos < png.length; ) {
		const end = pos + 8 + png.readUInt32BE(pos);
		if (png.toString("latin1", pos + 4, pos + 8) === "IDAT")
			idat.push(png.subarray(pos + 8, end));
		pos = end + 4;
	}
	const raw = zlib.inflateSync(Buffer.concat(idat));

	const stride = width * 4;
	assert.equal(raw.length, height * (stride + 1));
	const pixels = Buffer.alloc(height * stride);
	for (let y = 0; y < height; y++) {
		const filter = raw[y * (stride + 1)];
		for (let i = 0; i < stride; i++) {
			const pos = y * stride + i;
			const left = i >= 4 ? pixels[pos - 4] : 0;
			const up = y > 0 ? pixels[pos - stride] : 0;
			const upLeft = i >= 4 && y > 0 ? pixels[pos - stride - 4] : 0;
			let predicted;
			if (filter === 0) predicted = 0;
			else if (filter === 1) predicted = left;
			else if (filter === 2) predicted = up;
			else if (filter === 3) predicted = (left + up) >> 1;
			else if (filter === 4) {
				const p = left + up - upLeft;
				const [a, b, c] = [left, up, upLeft].map((v) => Math.abs(p - v));
				predicted = a <= b && a <= c ? left : b <= c ? up : upLeft;
			} else assert.fail(`unknown PNG filter ${filter}`);
			pixels[pos] = raw[y * (stride + 1) + 1 + i] + predicted;
		}
	}
	return { width, height, pixels };
};

const assertSameImage = (png, name) => {
	const [actual, expected] = [png, read(name)].map(decodePng);
	assert.deepEqual(
		[actual.width, actual.height],
		[expected.width, expected.height],
	);
	assert.ok(actual.pixels.equals(expected.pixels), `pixels differ from ${name}`);
};

// the .acb and the .awb files in the audio bundle
const readAudio = () => {
	const bundle = loadBundle("test_acb_awb.unity3d");
	return ["drama_mtg06_01.acb", "drama_mtg06_01.awb"].map((name) => ({
		name,
		data: bundle.text(find(bundle, name, "TextAsset").index),
	}));
};

// test_acb_awb.wav is the pcm_s16le output of the native build
const assertSameAudio = (pcm) => {
	assert.equal(pcm.channels, 2);
	assert.equal(pcm.sampleRate, 44100);
	assert.equal(pcm.samples.length, 303188 * 2);

	const wav = read("test_acb_awb.wav");
	const data = wav.indexOf("data") + 8;
	const s16 = new Int16Array(
		wav.buffer.slice(wav.byteOffset + data, wav.byteOffset + wav.length),
	);
	assert.equal(s16.length, pcm.samples.length);
	let maxDiff = 0;
	for (let i = 0; i < s16.length; i++) {
		const v = Math.max(
			-32768,
			Math.min(32767, Math.round(pcm.samples[i] * 32767)),
		);
		maxDiff = Math.max(maxDiff, Math.abs(v - s16[i]));
	}
	assert.ok(maxDiff <= 1, `max difference ${maxDiff}`);
};

const tests = {
	"decrypt text": () => {
		const plain = text.decrypt(read("test_text.gtx"));
		assert.deepEqual(Buffer.from(plain), read("test_text_decrypted.gtx"));
	},
	"encrypt text and decrypt back": () => {
		const plain = new TextEncoder().encode("Hello, world!");
		assert.deepEqual(text.decrypt(text.encrypt(plain)), plain);
	},
	"decrypt throws on bad data": () => {
		throwsKind("invalid-data", () => text.decrypt(new Uint8Array(7)));
	},
	"manifest parses and diffs": () => {
		const a = manifest.Manifest.parse(read("test1.msgpack"));
		const b = manifest.Manifest.parse(read("test2.msgpack"));
		assert.ok(a.len() > 0n);
		const entries = a.entries();
		assert.equal(BigInt(entries.length), a.len());
		assert.equal(
			entries.reduce((sum, e) => sum + e.size, 0n),
			a.assetSize(),
		);

		const diff = b.diff(a);
		assert.deepEqual(
			[diff.added.length, diff.updated.length, diff.removed.length],
			[8, 6, 0],
		);

		const back = a.diff(b);
		assert.deepEqual(
			diff.added.map((e) => e.name),
			back.removed.map((e) => e.name),
		);
		assert.deepEqual(
			diff.removed.map((e) => e.name),
			back.added.map((e) => e.name),
		);
		assert.equal(diff.updated.length, back.updated.length);
		assert.equal(
			a.diff(a).added.length +
				a.diff(a).updated.length +
				a.diff(a).removed.length,
			0,
		);
	},
	"manifest throws on bad data": () => {
		throwsKind("invalid-data", () =>
			manifest.Manifest.parse(new Uint8Array([1, 2, 3])),
		);
	},
	"bundle reads a TextAsset": () => {
		const bundle = loadBundle("test_text.unity3d");
		const objects = bundle.objects();
		assert.equal(objects.length, 2);
		const asset = objects.find((o) => o.class === "TextAsset");
		assert.equal(asset.name, "card_blst_014mir0034_zh.gtx");
		assert.equal(asset.pathId, 0x7aa6cd6cf23830a9n);
		assert.deepEqual(
			Buffer.from(bundle.text(asset.index)),
			read("test_text.gtx"),
		);
	},
	"bundle reads a Texture2D as PNG": () => {
		const bundle = loadBundle("test_image.unity3d");
		const texture = find(bundle, "014mir0011_0", "Texture2D");
		assertSameImage(bundle.texturePng(texture.index), "test_image.png");
	},
	"bundle reads a Sprite": () => {
		const bundle = loadBundle("test_image.unity3d");
		const texture = find(bundle, "014mir0011_0", "Texture2D");
		const sprite = find(bundle, "014mir0011_0_1", "Sprite");
		assert.deepEqual(bundle.sprite(sprite.index), {
			texturePathId: texture.pathId,
			texture: texture.index,
			rect: { x: 643, y: 733, width: 380, height: 290 },
		});
	},
	"bundle solves the puzzle of a card": () => {
		const bundle = loadBundle("test_image.unity3d");
		const texture = find(bundle, "014mir0011_0", "Texture2D");
		const images = bundle.solvedPngs(texture.index);
		assert.equal(images.length, 2);
		images.forEach((png, i) => {
			assertSameImage(png, `test_image_processed_${i}.png`);
		});
		assert.deepEqual(bundle.comics(), []);
	},
	"bundle solves the puzzle of a background": () => {
		const bundle = loadBundle("test_bg2d.unity3d");
		const texture = bundle.objects().find((o) => o.class === "Texture2D");
		const images = bundle.solvedPngs(texture.index);
		assert.equal(images.length, 1);
		assertSameImage(images[0], "test_bg2d_processed.png");
	},
	"bundle stacks a four-panel comic": () => {
		const bundle = loadBundle("test_ex4c.unity3d");
		const objects = bundle.objects();
		const comics = bundle.comics();
		assert.equal(comics.length, 1);
		const [{ name, strips }] = comics;
		assert.equal(name, "ex4c_00116");
		assert.deepEqual(
			Array.from(strips, (i) => objects[i].name),
			[0, 1, 2, 3, 4, 5].map((i) => `ex4c_00116_${i}`),
		);
		assertSameImage(bundle.comicPng(name), "test_ex4c.png");

		// a strip is not a puzzle, so the texture does not change
		const images = bundle.solvedPngs(strips[0]);
		assert.equal(images.length, 1);
		assert.deepEqual(images[0], bundle.texturePng(strips[0]));
	},
	"bundle throws the kind of the error": () => {
		throwsKind("invalid-data", () =>
			unity.Bundle.load(new Uint8Array(16), undefined),
		);
		throwsKind("invalid-data", () =>
			unity.Bundle.load(read("test_text.unity3d").subarray(0, 2000), undefined),
		);

		const bundle = loadBundle("test_text.unity3d");
		const { index } = bundle.objects().find((o) => o.class === "TextAsset");
		throwsKind("out-of-range", () => bundle.text(99));
		throwsKind("wrong-class", () => bundle.texturePng(index));
		throwsKind("wrong-class", () => bundle.solvedPngs(index));
		throwsKind("wrong-class", () => bundle.sprite(index));
		throwsKind("not-found", () => bundle.comicPng("ex4c_00000"));
	},
	"bundle does not hide a sprite that it cannot read": () => {
		// damages one sprite
		const data = Buffer.from(read("test_image.unity3d"));
		data[3425] ^= 0xff;
		const bundle = unity.Bundle.load(data, undefined);
		const texture = find(bundle, "014mir0011_0", "Texture2D");

		throwsKind("invalid-data", () => bundle.solvedPngs(texture.index));
		// the error is the same the second time
		throwsKind("invalid-data", () => bundle.solvedPngs(texture.index));
		assertSameImage(bundle.texturePng(texture.index), "test_image.png");
	},
	"a trap stops the instance only": () => {
		// malformed texture data, as in the tests of mltd-unity
		const data = Buffer.from(read("test_image.unity3d"));
		data[40080] ^= 0xff;
		const bundle = other.unity.Bundle.load(data, undefined);
		const { index } = find(bundle, "014mir0011_0", "Texture2D");

		// a trap has no payload, and all the later calls fail
		const isTrap = (e) => e instanceof Error && e.payload === undefined;
		assert.throws(() => bundle.texturePng(index), isTrap);
		assert.throws(() => other.text.encrypt(new Uint8Array(1)), isTrap);

		assert.equal(text.encrypt(new Uint8Array(1)).length, 16);
	},
	"type tree input is not supported": () => {
		throwsKind("unsupported", () => unity.TypeTrees.parse(new Uint8Array(16)));
	},
	"audio reads an .acb file with its .awb file": () => {
		const [acb, awb] = readAudio();
		const stream = {
			subsong: 1,
			file: awb.name,
			name: "drama_mtg06_01",
			channels: 2,
			sampleRate: 44100,
			samples: 303188n,
		};

		// the files can be given in both directions
		for (const files of [
			[acb, awb],
			[awb, acb],
		]) {
			const decoder = audio.Decoder.open(files[0], [files[1]]);
			assert.deepEqual(decoder.streams(), [stream]);
			assertSameAudio(decoder.decode(1));
		}

		// the name is in the .acb file, which is not given
		const decoder = audio.Decoder.open(awb, []);
		assert.deepEqual(decoder.streams(), [{ ...stream, name: "" }]);
		assertSameAudio(decoder.decode(1));
	},
	"audio finds the other names of .awb files": () => {
		const [acb, awb] = readAudio();
		for (const suffix of ["_streamfiles", "_STR"]) {
			const file = { name: `drama_mtg06_01${suffix}.awb`, data: awb.data };
			for (const decoder of [
				audio.Decoder.open(acb, [file]),
				audio.Decoder.open(file, [acb]),
			]) {
				const [stream] = decoder.streams();
				assert.equal(stream.file, file.name);
				assert.equal(stream.name, "drama_mtg06_01");
			}
		}
	},
	"audio throws if the .awb file is missing": () => {
		const [acb, awb] = readAudio();
		throwsKind("missing-companion", () => audio.Decoder.open(acb, []));
		throwsKind("missing-companion", () =>
			audio.Decoder.open(acb, [{ name: "other.awb", data: awb.data }]),
		);
	},
	"audio reads 24-bit PCM": () => {
		const samples = [0x123456, -0x123456, 0x7fffff, -0x7fffff];
		const data = Buffer.alloc(3000);
		for (let i = 0; i < 1000; i++) data.writeIntLE(samples[i % 4], i * 3, 3);
		const wav = Buffer.concat([Buffer.alloc(44), data]);
		wav.write("RIFF", 0);
		wav.writeUInt32LE(wav.length - 8, 4);
		wav.write("WAVEfmt ", 8);
		wav.writeUInt32LE(16, 16);
		wav.writeUInt16LE(1, 20); // PCM
		wav.writeUInt16LE(1, 22); // channels
		wav.writeUInt32LE(8000, 24);
		wav.writeUInt32LE(8000 * 3, 28);
		wav.writeUInt16LE(3, 32);
		wav.writeUInt16LE(24, 34);
		wav.write("data", 36);
		wav.writeUInt32LE(data.length, 40);

		const decoder = audio.Decoder.open({ name: "a.wav", data: wav }, []);
		const [info] = decoder.streams();
		assert.equal(info.samples, 1000n);
		const pcm = decoder.decode(1);
		assert.equal(pcm.samples.length, 1000);
		samples.forEach((s, i) => {
			assert.ok(Math.abs(pcm.samples[i] - s / 0x7fffff) < 1e-6);
		});

		throwsKind("out-of-range", () => decoder.decode(0));
		throwsKind("out-of-range", () => decoder.decode(2));
	},
	"audio throws on bad data and a bad name": () => {
		for (const name of ["bad.acb", "a\0.acb"]) {
			throwsKind("invalid-data", () =>
				audio.Decoder.open({ name, data: new Uint8Array(64) }, []),
			);
		}
	},
};

let failed = 0;
for (const [name, test] of Object.entries(tests)) {
	try {
		test();
		console.log(`ok   ${name}`);
	} catch (e) {
		failed++;
		console.log(`FAIL ${name}\n${e.stack}`);
		if (e.payload) console.log(e.payload);
	}
}
process.exit(failed ? 1 : 0);
