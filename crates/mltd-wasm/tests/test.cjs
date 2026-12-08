// Usage: node crates/mltd-wasm/tests/test.cjs <pkg dir> <test assets dir>

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const [pkgDir, assets] = process.argv.slice(2).map((p) => path.resolve(p));
const m = require(path.join(pkgDir, "mltd_wasm.js"));
const read = (name) => fs.readFileSync(path.join(assets, name));

// width and height in the IHDR chunk of a PNG file
const pngSize = (png) => [png.readUInt32BE(16), png.readUInt32BE(20)];

const tests = {
	"decrypt text": () => {
		const plain = m.decryptText(read("test_text.gtx"));
		assert.deepEqual(Buffer.from(plain), read("test_text_decrypted.gtx"));
	},
	"encrypt text and decrypt back": () => {
		const text = new TextEncoder().encode("Hello, world!");
		assert.deepEqual(m.decryptText(m.encryptText(text)), text);
	},
	"decryptText throws on bad data": () => {
		assert.throws(() => m.decryptText(new Uint8Array(7)));
	},
	"manifest parses and diffs": () => {
		const a = new m.Manifest(read("test1.msgpack"));
		const b = new m.Manifest(read("test2.msgpack"));
		assert.ok(a.length > 0);
		assert.equal(a.entries().size, a.length);
		const diff = a.diff(b);
		assert.ok(
			diff.added instanceof Map &&
				diff.updated instanceof Map &&
				diff.removed instanceof Map,
		);
	},
	"Bundle reads a TextAsset": () => {
		const bundle = new m.Bundle(read("test_text.unity3d"));
		const objects = bundle.objects();
		assert.equal(objects.length, 2);
		const text = objects.find((o) => o.class === "TextAsset");
		assert.equal(text.name, "card_blst_014mir0034_zh.gtx");
		assert.equal(text.pathId, 0x7aa6cd6cf23830a9n);
		assert.deepEqual(
			Buffer.from(bundle.text(text.index)),
			read("test_text.gtx"),
		);
	},
	"Bundle reads a Texture2D as PNG": () => {
		const bundle = new m.Bundle(read("test_image.unity3d"));
		const texture = bundle
			.objects()
			.find((o) => o.name === "014mir0011_0" && o.class === "Texture2D");
		const png = Buffer.from(bundle.texturePng(texture.index));
		assert.deepEqual(
			png.subarray(0, 8),
			Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
		);
		assert.deepEqual(pngSize(png), pngSize(read("test_image.png")));
	},
	"Bundle throws on bad data and bad index": () => {
		assert.throws(() => new m.Bundle(new Uint8Array(16)));
		const bundle = new m.Bundle(read("test_text.unity3d"));
		assert.throws(() => bundle.text(99), /out of range/);
		assert.throws(() => bundle.texturePng(0));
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
