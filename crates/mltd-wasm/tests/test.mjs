// Tests of the jco output of the component, with the test assets of the repository.
//
// Usage: node crates/mltd-wasm/tests/test.mjs <jco output dir> <test assets dir>

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const [pkgDir, assets] = process.argv.slice(2).map((p) => path.resolve(p));
const { text, manifest, unity, audio } = await import(pathToFileURL(path.join(pkgDir, "mltd_wasm.js")).href);
const read = (name) => fs.readFileSync(path.join(assets, name));

// a WIT result error is thrown as an Error whose payload is the error string
const throwsPayload = (f, pattern) =>
	assert.throws(f, (e) => typeof e.payload === "string" && (!pattern || pattern.test(e.payload)));

// width and height in the IHDR chunk of a PNG file
const pngSize = (png) => [png.readUInt32BE(16), png.readUInt32BE(20)];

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
		throwsPayload(() => text.decrypt(new Uint8Array(7)));
	},
	"manifest parses and diffs": () => {
		const a = manifest.Manifest.parse(read("test1.msgpack"));
		const b = manifest.Manifest.parse(read("test2.msgpack"));
		assert.ok(a.len() > 0n);
		const entries = a.entries();
		assert.equal(BigInt(entries.length), a.len());
		assert.equal(entries.reduce((sum, e) => sum + e.size, 0n), a.assetSize());

		const diff = b.diff(a);
		assert.deepEqual([diff.added.length, diff.updated.length, diff.removed.length], [8, 6, 0]);

		// the reverse swaps added and removed
		const back = a.diff(b);
		assert.deepEqual(diff.added.map((e) => e.name), back.removed.map((e) => e.name));
		assert.deepEqual(diff.removed.map((e) => e.name), back.added.map((e) => e.name));
		assert.equal(diff.updated.length, back.updated.length);
		assert.equal(a.diff(a).added.length + a.diff(a).updated.length + a.diff(a).removed.length, 0);
	},
	"manifest throws on bad data": () => {
		throwsPayload(() => manifest.Manifest.parse(new Uint8Array([1, 2, 3])));
	},
	"bundle reads a TextAsset": () => {
		const bundle = unity.Bundle.load(read("test_text.unity3d"));
		const objects = bundle.objects();
		assert.equal(objects.length, 2);
		const asset = objects.find((o) => o.class === "TextAsset");
		assert.equal(asset.name, "card_blst_014mir0034_zh.gtx");
		assert.equal(asset.pathId, 0x7aa6cd6cf23830a9n);
		assert.deepEqual(Buffer.from(bundle.text(asset.index)), read("test_text.gtx"));
	},
	"bundle reads a Texture2D as PNG": () => {
		const bundle = unity.Bundle.load(read("test_image.unity3d"));
		const texture = bundle.objects().find((o) => o.name === "014mir0011_0" && o.class === "Texture2D");
		const png = Buffer.from(bundle.texturePng(texture.index));
		assert.deepEqual(png.subarray(0, 8), Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]));
		assert.deepEqual(pngSize(png), pngSize(read("test_image.png")));
	},
	"bundle throws on bad data and bad index": () => {
		throwsPayload(() => unity.Bundle.load(new Uint8Array(16)));
		const bundle = unity.Bundle.load(read("test_text.unity3d"));
		throwsPayload(() => bundle.text(99), /out of range/);
		throwsPayload(() => bundle.texturePng(0));
	},
	"audio lists the streams": () => {
		assert.deepEqual(audio.streams("test_acb.acb", read("test_acb.acb")), [
			{ subsong: 1, name: "song3_00test_bgm", channels: 2, sampleRate: 44100, samples: 882000n },
		]);
	},
	"audio decodes like the native build": () => {
		const pcm = audio.decode("test_acb.acb", read("test_acb.acb"), 1);
		assert.equal(pcm.channels, 2);
		assert.equal(pcm.sampleRate, 44100);
		assert.equal(pcm.samples.length, 882000 * 2);

		// test_acb.wav is the pcm_s16le output of the native build
		const wav = read("test_acb.wav");
		const data = wav.indexOf("data") + 8;
		const s16 = new Int16Array(wav.buffer.slice(wav.byteOffset + data, wav.byteOffset + wav.length));
		assert.equal(s16.length, pcm.samples.length);
		let maxDiff = 0;
		for (let i = 0; i < s16.length; i++) {
			const v = Math.max(-32768, Math.min(32767, Math.round(pcm.samples[i] * 32767)));
			maxDiff = Math.max(maxDiff, Math.abs(v - s16[i]));
		}
		assert.ok(maxDiff <= 1, `max difference ${maxDiff}`);
	},
	"audio encodes wav like the native build": () => {
		const wav = Buffer.from(
			audio.encode("test_acb.acb", read("test_acb.acb"), 1, { codec: "pcm_s16le", format: "wav" }),
		);
		const expected = read("test_acb.wav");
		const data = (b) => b.subarray(b.indexOf("data") + 8);
		assert.equal(wav.subarray(0, 4).toString(), "RIFF");
		assert.ok(data(wav).equals(data(expected)), "PCM data is not the same");
	},
	"audio encodes flac and m4a": () => {
		const acb = read("test_acb.acb");
		const flac = Buffer.from(audio.encode("test_acb.acb", acb, 1, { codec: "flac", format: "flac" }));
		assert.equal(flac.subarray(0, 4).toString(), "fLaC");
		const m4a = Buffer.from(
			audio.encode("test_acb.acb", acb, 1, { codec: "aac", format: "m4a", bitRate: 192000n }),
		);
		assert.equal(m4a.subarray(4, 8).toString(), "ftyp");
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

		const [info] = audio.streams("a.wav", wav);
		assert.equal(info.samples, 1000n);
		const pcm = audio.decode("a.wav", wav, 1);
		assert.equal(pcm.samples.length, 1000);
		samples.forEach((s, i) => assert.ok(Math.abs(pcm.samples[i] - s / 0x7fffff) < 1e-6));
		const out = Buffer.from(audio.encode("a.wav", wav, 1, { codec: "flac", format: "flac" }));
		assert.equal(out.subarray(0, 4).toString(), "fLaC");

		// this format has no subsongs
		throwsPayload(() => audio.decode("a.wav", wav, 2), /out of range/);
	},
	"audio throws on bad arguments": () => {
		const acb = read("test_acb.acb");
		throwsPayload(() => audio.streams("a\0.acb", acb), /NUL byte/);
		const options = { codec: "aac", format: "m4a", bitRate: 192n };
		throwsPayload(() => audio.encode("test_acb.acb", acb, 1, options), /bit rate/);
	},
	"audio throws on bad data and bad subsong": () => {
		throwsPayload(() => audio.streams("bad.acb", new Uint8Array(64)));
		throwsPayload(() => audio.decode("test_acb.acb", read("test_acb.acb"), 2));
		const options = { codec: "flac", format: "flac" };
		throwsPayload(() => audio.encode("test_acb.acb", read("test_acb.acb"), 2, options));
		throwsPayload(() => audio.encode("test_acb.acb", read("test_acb.acb"), 1, { codec: "mp3", format: "mp3" }));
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
	}
}
process.exit(failed ? 1 : 0);
