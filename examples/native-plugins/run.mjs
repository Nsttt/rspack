// End-to-end check of the native loaders and plugins PoC.
//
//   node examples/native-plugins/run.mjs
//
// Builds the example extensions (Rust + C), runs Rspack from packages/rspack
// against the fixtures, executes the bundles and checks the results.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '../..');
const loaderFixture = path.join(here, 'fixture');
const pluginFixture = path.join(here, 'plugin-fixture');
const dist = path.join(here, 'dist');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'rspack-native-'));
const ext = { darwin: 'dylib', win32: 'dll' }[process.platform] ?? 'so';
const sdkInclude = path.join(repo, 'crates/rspack_native_sdk/include');

const { rspack } = await import(
  pathToFileURL(path.join(repo, 'packages/rspack/dist/index.js')).href
);
const { NativePlugin } = rspack.experiments;
const require = createRequire(import.meta.url);
const { SourceMapConsumer } = require(
  path.join(
    repo,
    'node_modules/.pnpm/source-map@0.6.1/node_modules/source-map',
  ),
);

// ---------------------------------------------------------------------------
// Build the extensions.
// ---------------------------------------------------------------------------
fs.mkdirSync(dist, { recursive: true });
const lib = (name) => path.join(dist, `lib${name}.${ext}`);
const cc = (name, src) =>
  execFileSync(
    'cc',
    ['-shared', '-fPIC', '-O2', `-I${sdkInclude}`, '-o', lib(name), src],
    { stdio: 'inherit' },
  );
const ccInline = (name, code) => {
  const src = path.join(tmp, `${name}.c`);
  fs.writeFileSync(src, `#include "rspack_native.h"\n${code}\n`);
  cc(name, src);
};

console.log('• building Rust extensions (cargo workspace)');
execFileSync('cargo', ['build', '--release', '--quiet'], {
  cwd: here,
  stdio: 'inherit',
});
for (const name of [
  'txt_loader_rs',
  'optimizer_rs',
  'namer_rs',
  'reporter_rs',
  'graph_report_rs',
]) {
  fs.copyFileSync(
    path.join(here, `target/release/lib${name}.${ext}`),
    lib(name),
  );
}

console.log('• building C extensions');
cc('prepend_loader', path.join(here, 'loaders/prepend-loader-c/prepend.c'));
cc('resolver_c', path.join(here, 'plugins/resolver-c/resolver.c'));
cc('manifest_c', path.join(here, 'plugins/manifest-c/manifest.c'));
ccInline(
  'bad_abi_loader',
  'uint32_t rspack_native_loader_abi_version(void) { return 999; }',
);
ccInline(
  'bad_abi_plugin',
  'uint32_t rspack_native_plugin_abi_version(void) { return 999; }',
);
// Taps process_assets but forgets to export it.
ccInline(
  'missing_hook_plugin',
  `uint32_t rspack_native_plugin_abi_version(void) { return RSPACK_NATIVE_PLUGIN_ABI_VERSION; }
int32_t rspack_native_plugin_init(const RspackPluginApi *api, RspackPluginCall call,
    const uint8_t *o, uintptr_t n, void **state) {
  api->tap(call, RSPACK_HOOK_PROCESS_ASSETS);
  *state = 0;
  return RSPACK_PLUGIN_OK;
}`,
);

console.log('• building Go extensions (go build -buildmode=c-shared)');
for (const name of ['txt-loader-go', 'resolver-go', 'optimizer-go']) {
  execFileSync(
    'go',
    [
      'build',
      '-buildmode=c-shared',
      '-o',
      lib(name.replaceAll('-', '_')),
      `./${name}`,
    ],
    { cwd: path.join(here, 'go'), stdio: 'inherit' },
  );
}

// ---------------------------------------------------------------------------
// Helpers.
// ---------------------------------------------------------------------------
function run(compiler) {
  return new Promise((resolve, reject) => {
    compiler.run((err, stats) => (err ? reject(err) : resolve(stats)));
  });
}

async function build(config) {
  const compiler = rspack(config);
  try {
    return await run(compiler);
  } finally {
    await new Promise((resolve) => compiler.close(resolve));
  }
}

function baseConfig(name, overrides = {}) {
  return {
    mode: 'development',
    context: loaderFixture,
    target: 'node',
    devtool: false,
    cache: false,
    output: {
      path: path.join(tmp, name),
      filename: 'main.js',
      library: { type: 'commonjs2' },
    },
    ...overrides,
  };
}

function errorsOf(stats) {
  return stats.toString({ all: false, errors: true, colors: false });
}

/** Original position of the first `pattern` match in a bundle. */
function originalPosition(bundlePath, pattern) {
  const code = fs.readFileSync(bundlePath, 'utf8');
  const mapFile = /sourceMappingURL=(\S+)/.exec(code)?.[1];
  assert.ok(mapFile, `${bundlePath} has a sourceMappingURL`);
  const map = JSON.parse(
    fs.readFileSync(path.join(path.dirname(bundlePath), mapFile), 'utf8'),
  );
  const lines = code.split('\n');
  const line = lines.findIndex((l) => pattern.test(l));
  assert.ok(line >= 0, `found ${pattern} in bundle`);
  const column = lines[line].search(pattern);
  return new SourceMapConsumer(map).originalPositionFor({
    line: line + 1,
    column,
  });
}

const results = [];
const timings = {};
async function scenario(tier, name, fn) {
  const start = performance.now();
  try {
    await fn();
    results.push([tier, name, 'pass', performance.now() - start]);
    console.log(`  ✓ [${tier}] ${name}`);
  } catch (error) {
    results.push([tier, name, 'FAIL', performance.now() - start]);
    console.log(`  ✗ [${tier}] ${name}\n${error.stack ?? error}`);
  }
}

async function bestOf(times, fn) {
  let best = Infinity;
  for (let i = 0; i < times; i++) {
    const start = performance.now();
    await fn(i);
    best = Math.min(best, performance.now() - start);
  }
  return best;
}

console.log('\nScenarios');

// ===========================================================================
// Tier 1: loaders
// ===========================================================================
const txtLib = lib('txt_loader_rs');
const prependLib = lib('prepend_loader');

await scenario(
  'T1',
  'txt (Rust) + prepend (C) + JS loader + builtin:swc-loader',
  async () => {
    const config = baseConfig('loaders', {
      entry: './src/index.js',
      devtool: 'source-map',
      module: {
        rules: [
          {
            test: /\.txt$/,
            type: 'javascript/auto',
            use: [
              {
                loader: `native:${txtLib}`,
                options: { prefix: 'Greeting: ' },
              },
              { loader: path.join(loaderFixture, 'js-suffix-loader.cjs') },
            ],
          },
          {
            test: /banner\.js$/,
            use: [
              {
                loader: `native:${prependLib}`,
                options: { line: '/* prepended by C */' },
              },
              {
                loader: 'builtin:swc-loader',
                options: { jsc: { parser: { syntax: 'ecmascript' } } },
              },
            ],
          },
        ],
      },
    });
    const stats = await build(config);
    const json = stats.toJson({ all: false, errors: true, warnings: true });
    assert.deepEqual(json.errors, [], 'no errors');

    const bundlePath = path.join(config.output.path, 'main.js');
    const mod = require(bundlePath);
    assert.equal(mod.greeting, 'Greeting: Hello from Rust! (via JS)');
    assert.equal(mod.empty, 'Greeting: ');
    assert.equal(mod.banner(), 'banner');
    assert.equal(json.warnings.length, 1, JSON.stringify(json.warnings));
    assert.match(json.warnings[0].message, /empty\.txt is empty/);
    assert.ok(
      fs.readFileSync(bundlePath, 'utf8').includes('/* prepended by C */'),
    );
    const original = originalPosition(bundlePath, /return\s+["']banner["']/);
    assert.match(original.source ?? '', /banner\.js$/);
    assert.equal(original.line, 2, `mapped to ${JSON.stringify(original)}`);
    const missing = [...stats.compilation.missingDependencies];
    assert.ok(missing.some((p) => p.endsWith('greeting.txt.meta')));
  },
);

await scenario('T1', 'persistent cache round trip', async () => {
  const cacheDir = path.join(tmp, 'cache');
  for (const n of [1, 2]) {
    const config = baseConfig(`cache-${n}`, {
      entry: './src/index.js',
      cache: {
        type: 'persistent',
        storage: { type: 'filesystem', directory: cacheDir },
      },
      module: {
        rules: [
          {
            test: /\.txt$/,
            type: 'javascript/auto',
            use: [{ loader: `native:${txtLib}` }],
          },
          { test: /banner\.js$/, use: [{ loader: `native:${prependLib}` }] },
        ],
      },
    });
    const stats = await build(config);
    assert.ok(!stats.hasErrors(), errorsOf(stats));
    const mod = require(path.join(config.output.path, 'main.js'));
    assert.equal(mod.greeting, 'Hello from Rust!');
  }
});

// ===========================================================================
// Tier 2 + 3: plugins, all at once on one build
// ===========================================================================
const reportFile = path.join(tmp, 'report.log');
const pluginPlugins = () => [
  new NativePlugin({ path: lib('resolver_c') }),
  new NativePlugin({ path: lib('optimizer_rs') }),
  new NativePlugin({ path: lib('namer_rs') }),
  new NativePlugin({ path: lib('graph_report_rs') }),
  new NativePlugin({ path: lib('reporter_rs'), options: { file: reportFile } }),
];

await scenario(
  'T2+T3',
  'resolver (C) + optimizer + namer + graph report + reporter (Rust)',
  async () => {
    const config = baseConfig('plugins', {
      context: pluginFixture,
      entry: './src/index.js',
      devtool: 'source-map',
      plugins: pluginPlugins(),
    });
    const stats = await build(config);
    assert.ok(!stats.hasErrors(), errorsOf(stats));
    const out = config.output.path;

    // namer: the entry file was renamed after its entry module.
    assert.ok(!fs.existsSync(path.join(out, 'main.js')), 'main.js renamed');
    const bundlePath = path.join(out, 'rust-index.js');
    const mod = require(bundlePath);

    // resolver: `custom:greeting` → ./greeting.js, `ignore:` dropped.
    assert.equal(mod.greeting, 'Hello from native resolver!');
    assert.equal(mod.analytics, 'ignored');
    // The async chunk still loads from the renamed entry.
    assert.equal((await mod.loadLazy()).lazy, 'lazy chunk');

    // graph report: module and chunk graphs as seen by the plugin.
    const graph = JSON.parse(fs.readFileSync(path.join(out, 'graph.json')));
    const byFile = (f) =>
      graph.modules.findIndex((m) => m.resource?.endsWith(`/src/${f}`));
    const [index, greeting, lazy] = ['index.js', 'greeting.js', 'lazy.js'].map(
      byFile,
    );
    assert.ok(index >= 0 && greeting >= 0 && lazy >= 0, 'modules found');
    assert.ok(graph.modules[index].dependencies.includes(greeting));
    assert.ok(graph.modules[index].dependencies.includes(lazy));
    assert.ok(graph.modules[greeting].size > 0);
    const main = graph.chunks.find((c) => c.initial);
    const async = graph.chunks.find((c) => !c.initial);
    assert.deepEqual(main.files, ['rust-index.js'], 'chunk files after rename');
    assert.deepEqual(main.entryModules, [index]);
    assert.ok(main.modules.includes(greeting));
    assert.ok(async.modules.includes(lazy) && !main.modules.includes(lazy));

    // optimizer: every JS asset got the banner, with the graph's counts.
    const jsAssets = fs.readdirSync(out).filter((f) => f.endsWith('.js'));
    assert.equal(jsAssets.length, 2);
    for (const file of jsAssets) {
      const first = fs
        .readFileSync(path.join(out, file), 'utf8')
        .split('\n')[0];
      assert.equal(
        first,
        `/* optimized by Rust: modules=${graph.modules.length} chunks=${graph.chunks.length} type=js map=true */`,
      );
    }
    // ...and shifted the source map: still maps to banner.js line 2.
    const original = originalPosition(bundlePath, /return\s+["']banner["']/);
    assert.match(original.source ?? '', /banner\.js$/);
    assert.equal(original.line, 2, `mapped to ${JSON.stringify(original)}`);

    // reporter
    const report = fs.readFileSync(reportFile, 'utf8').trim().split('\n');
    assert.equal(report[0], 'build 1 starting');
    assert.match(
      report[1],
      new RegExp(
        `^build 1 succeeded: ${graph.chunks.length} chunks, \\d+ assets, ${graph.modules.length} modules, 0 warnings$`,
      ),
    );
  },
);

await scenario(
  'T3',
  'reporter keeps state across rebuilds and reports failures',
  async () => {
    const file = path.join(tmp, 'rebuild.log');
    const compiler = rspack(
      baseConfig('rebuilds', {
        context: pluginFixture,
        entry: './src/index.js',
        plugins: [
          new NativePlugin({ path: lib('resolver_c') }),
          new NativePlugin({ path: lib('reporter_rs'), options: { file } }),
        ],
      }),
    );
    await run(compiler);
    await run(compiler);
    await new Promise((resolve) => compiler.close(resolve));

    const failing = await build(
      baseConfig('failing', {
        context: pluginFixture,
        entry: './src/broken.js',
        plugins: [
          new NativePlugin({ path: lib('reporter_rs'), options: { file } }),
        ],
      }),
    );
    assert.ok(failing.hasErrors());

    const log = fs.readFileSync(file, 'utf8');
    assert.match(log, /^build 1 starting\nbuild 1 succeeded: /m);
    assert.match(log, /^build 2 starting\nbuild 2 succeeded: /m);
    assert.match(
      log,
      /^build 1 failed with 1 errors:\n {2}- .*Can't resolve '\.\/does-not-exist\.js'/m,
    );
  },
);

// ===========================================================================
// Tier 3 in C
// ===========================================================================
await scenario(
  'T3 C',
  'manifest (C): chunk graph, update, emit and delete assets',
  async () => {
    const config = baseConfig('manifest-c', {
      context: pluginFixture,
      entry: './src/index.js',
      plugins: [
        new NativePlugin({ path: lib('resolver_c') }),
        // Same stage (REPORT): runs first, emits graph.json.
        new NativePlugin({ path: lib('graph_report_rs') }),
        // Then deletes it.
        new NativePlugin({
          path: lib('manifest_c'),
          options: { delete: 'graph.json' },
        }),
      ],
    });
    const stats = await build(config);
    const json = stats.toJson({ all: false, errors: true, warnings: true });
    assert.deepEqual(json.errors, []);
    assert.deepEqual(json.warnings, []);
    const out = config.output.path;

    assert.ok(!fs.existsSync(path.join(out, 'graph.json')), 'deleted by C');
    const manifest = JSON.parse(
      fs.readFileSync(path.join(out, 'manifest.json'), 'utf8'),
    );
    const main = manifest.chunks.find((c) => c.initial);
    const lazy = manifest.chunks.find((c) => !c.initial);
    assert.equal(main.name, 'main');
    assert.deepEqual(main.files, ['main.js']);
    assert.match(main.entry, /plugin-fixture\/src\/index\.js$/);
    assert.equal(lazy.modules, 1);
    assert.equal(lazy.entry, null);

    for (const chunk of manifest.chunks) {
      for (const file of chunk.files) {
        const code = fs.readFileSync(path.join(out, file), 'utf8');
        assert.ok(
          code.endsWith(
            `/* chunk ${chunk.name ?? 'anon'}: ${chunk.modules} modules, footer added by C */\n`,
          ),
          `${file} has the C footer`,
        );
      }
    }
    const mod = require(path.join(out, 'main.js'));
    assert.equal(mod.greeting, 'Hello from native resolver!');
    assert.equal((await mod.loadLazy()).lazy, 'lazy chunk');
  },
);

// ===========================================================================
// Go: three libraries, so three Go runtimes, in one process
// ===========================================================================
const goFixture = path.join(here, 'go-fixture');
await scenario(
  'Go',
  'loader (T1) + resolver (T2) + optimizer (T3), one build',
  async () => {
    const doneFile = path.join(tmp, 'go-done.log');
    const config = baseConfig('go', {
      context: goFixture,
      entry: './src/index.js',
      devtool: 'source-map',
      module: {
        rules: [
          {
            test: /\.txt$/,
            type: 'javascript/auto',
            use: [
              {
                loader: `native:${lib('txt_loader_go')}`,
                options: { prefix: 'Go says: ' },
              },
            ],
          },
        ],
      },
      plugins: [
        new NativePlugin({ path: lib('resolver_go') }),
        new NativePlugin({
          path: lib('optimizer_go'),
          options: { file: doneFile },
        }),
      ],
    });
    const stats = await build(config);
    assert.ok(!stats.hasErrors(), errorsOf(stats));
    const out = config.output.path;
    const bundlePath = path.join(out, 'main.js');
    const mod = require(bundlePath);
    assert.equal(mod.greeting, 'Go says: Hello from Go!');
    assert.equal(mod.answer, 42);
    assert.equal(mod.analytics, 'ignored');
    assert.equal((await mod.loadLazy()).lazy, 'lazy chunk');

    const modules = stats.toJson({ all: false, modules: true }).modules.length;
    for (const file of fs.readdirSync(out).filter((f) => f.endsWith('.js'))) {
      const first = fs
        .readFileSync(path.join(out, file), 'utf8')
        .split('\n')[0];
      assert.match(
        first,
        /^\/\* optimized by Go: modules=\d+ chunks=2 type=js map=true \*\/$/,
      );
    }
    const original = originalPosition(bundlePath, /return\s+["']banner["']/);
    assert.match(original.source ?? '', /banner\.js$/);
    assert.equal(original.line, 2, `mapped to ${JSON.stringify(original)}`);

    // done: read only, so emitting is refused.
    const done = fs.readFileSync(doneFile, 'utf8').trim();
    assert.match(done, /^done: modules=\d+ errors=0 emitAllowed=false$/);
    assert.ok(modules > 0);
    assert.ok(!fs.existsSync(path.join(out, 'late.txt')));
  },
);

// ===========================================================================
// Failures surface as normal Rspack errors
// ===========================================================================
async function expectError(tier, name, pattern, makeConfig) {
  await scenario(tier, name, async () => {
    let text;
    try {
      const stats = await build(makeConfig());
      assert.ok(stats.hasErrors(), 'expected the build to fail');
      text = errorsOf(stats);
    } catch (error) {
      // Plugin construction errors fail compiler creation; Rspack keeps the
      // plugin's message in `cause`.
      text = `${error?.message}\n${error?.cause?.message ?? ''}`;
    }
    assert.match(text, pattern);
  });
}

const loaderConfig = (use, entry = './src/greeting.txt') =>
  baseConfig('error', {
    entry,
    module: { rules: [{ test: /\.txt$/, type: 'javascript/auto', use }] },
  });
const pluginConfig = (plugins, entry = './src/index.js') =>
  baseConfig('error', { context: pluginFixture, entry, plugins });

await expectError(
  'T1',
  'loader init error (bad options)',
  /`prefix` must be a string, got 123/,
  () =>
    loaderConfig([{ loader: `native:${txtLib}`, options: { prefix: 123 } }]),
);
await expectError(
  'T1',
  'loader panic is caught',
  /native loader panicked: example transform panic/,
  () => loaderConfig([{ loader: `native:${txtLib}` }], './panic.txt'),
);
await expectError(
  'T1',
  'loader ABI mismatch',
  /built for ABI v999, but this Rspack implements v1/,
  () => loaderConfig([{ loader: `native:${lib('bad_abi_loader')}` }]),
);
await expectError(
  'T1',
  'loader library missing',
  /can't resolve native loader `\.\/does-not-exist\.dylib`/,
  () => loaderConfig([{ loader: 'native:./does-not-exist.dylib' }]),
);
await expectError(
  'T2',
  'plugin init error (C, bad options)',
  /resolver-c: `prefix` must not be empty/,
  () =>
    pluginConfig([
      new NativePlugin({ path: lib('resolver_c'), options: { prefix: '' } }),
    ]),
);
await expectError(
  'T3',
  'plugin hook error',
  /failed in process_assets: optimizer-rs: asked to fail/,
  () =>
    pluginConfig([
      new NativePlugin({
        path: lib('resolver_c'),
      }),
      new NativePlugin({ path: lib('optimizer_rs'), options: { fail: true } }),
    ]),
);
await expectError(
  'T3',
  'plugin panic is caught',
  /native plugin panicked in process_assets: namer-rs: asked to panic/,
  () =>
    pluginConfig([
      new NativePlugin({ path: lib('resolver_c') }),
      new NativePlugin({ path: lib('namer_rs'), options: { panic: true } }),
    ]),
);
await expectError(
  'T3',
  'plugin ABI mismatch',
  /native plugin .* was built for ABI v999, but this Rspack implements v1/,
  () => pluginConfig([new NativePlugin({ path: lib('bad_abi_plugin') })]),
);
await expectError(
  'T3',
  'plugin taps a hook it does not export',
  /taps a hook but does not export `rspack_native_plugin_process_assets`/,
  () => pluginConfig([new NativePlugin({ path: lib('missing_hook_plugin') })]),
);

await expectError(
  'Go',
  'Go loader panic is recovered',
  /Go loader panicked: example Go transform panic/,
  () =>
    baseConfig('error', {
      context: goFixture,
      entry: './panic.txt',
      module: {
        rules: [
          {
            test: /\.txt$/,
            type: 'javascript/auto',
            use: [{ loader: `native:${lib('txt_loader_go')}` }],
          },
        ],
      },
    }),
);
await expectError(
  'Go',
  'Go plugin init error (bad options)',
  /cannot unmarshal number into Go struct field Optimizer\.file of type string/,
  () =>
    pluginConfig([
      new NativePlugin({ path: lib('optimizer_go'), options: { file: 123 } }),
    ]),
);
await expectError(
  'Go',
  'Go plugin-only library used as a loader',
  /this library does not register a loader/,
  () => loaderConfig([{ loader: `native:${lib('resolver_go')}` }]),
);

// ===========================================================================
// Native vs. JS, same work. Trivial transforms: this mostly measures the cost
// of crossing into JS, not real workloads.
// ===========================================================================
const MANY = 3000;
const manyDir = path.join(tmp, 'many');
fs.mkdirSync(path.join(manyDir, 'src'), { recursive: true });
for (let i = 0; i < MANY; i++) {
  fs.writeFileSync(
    path.join(manyDir, 'src', `f${i}.txt`),
    `file ${i} ${'x'.repeat(i % 200)}`,
  );
  fs.writeFileSync(
    path.join(manyDir, 'src', `m${i}.js`),
    `export default ${i};\n`,
  );
}
const indexOf = (kind) =>
  Array.from({ length: MANY }, (_, i) =>
    kind === 'txt'
      ? `import f${i} from './f${i}.txt';`
      : `import m${i} from 'custom:m${i}';`,
  ).join('\n') +
  `\nexport default [${Array.from({ length: MANY }, (_, i) => (kind === 'txt' ? `f${i}` : `m${i}`)).join(',')}];\n`;
fs.writeFileSync(path.join(manyDir, 'src', 'txt.js'), indexOf('txt'));
fs.writeFileSync(path.join(manyDir, 'src', 'custom.js'), indexOf('custom'));

const jsTxtLoader = path.join(tmp, 'txt-js-loader.cjs');
fs.writeFileSync(
  jsTxtLoader,
  'module.exports = function (s) { const o = this.getOptions() || {}; return `export default ${JSON.stringify((o.prefix || "") + s)};\\n`; };\n',
);
class JsResolverPlugin {
  apply(compiler) {
    compiler.hooks.normalModuleFactory.tap('JsResolver', (nmf) => {
      nmf.hooks.beforeResolve.tap('JsResolver', (data) => {
        if (data.request.startsWith('ignore:')) return false;
        if (data.request.startsWith('custom:')) {
          data.request = path.join(data.context, `${data.request.slice(7)}.js`);
        }
      });
    });
  }
}
class JsGraphReportPlugin {
  apply(compiler) {
    compiler.hooks.thisCompilation.tap('JsGraphReport', (compilation) => {
      compilation.hooks.processAssets.tap(
        { name: 'JsGraphReport', stage: 5000 },
        () => {
          const modules = [...compilation.modules];
          const index = new Map(modules.map((m, i) => [m.identifier(), i]));
          const idx = (m) => (m ? index.get(m.identifier()) : undefined);
          const report = {
            modules: modules.map((m) => ({
              identifier: m.identifier(),
              resource: m.resource ?? null,
              size: m.size(),
              dependencies: compilation.moduleGraph
                .getOutgoingConnections(m)
                .map((c) => idx(c.module))
                .filter((i) => i !== undefined),
            })),
            chunks: [...compilation.chunks].map((c) => ({
              id: c.id,
              name: c.name,
              initial: c.canBeInitial(),
              files: [...c.files],
              modules: compilation.chunkGraph.getChunkModules(c).map(idx),
            })),
          };
          compilation.emitAsset(
            'graph.json',
            new compiler.webpack.sources.RawSource(JSON.stringify(report)),
          );
        },
      );
    });
  }
}

async function compare(tier, label, variants, check) {
  for (const [kind, makeConfig] of variants) {
    await scenario(tier, `${label}: ${kind}`, async () => {
      timings[`${label}: ${kind}`] = await bestOf(3, async (i) => {
        const config = makeConfig(`${label}-${kind}-${i}`.replace(/\W+/g, '-'));
        const stats = await build(config);
        assert.ok(!stats.hasErrors(), errorsOf(stats));
        check(config);
      });
    });
  }
}

const manyConfig = (name, entry, extra) =>
  baseConfig(name, { context: manyDir, entry, ...extra });

await compare(
  'T1',
  `${MANY} modules through a txt loader`,
  [
    ['native (Rust)', `native:${txtLib}`],
    ['native (Go)', `native:${lib('txt_loader_go')}`],
    ['js', jsTxtLoader],
  ].map(([kind, loader]) => [
    kind,
    (name) =>
      manyConfig(name, './src/txt.js', {
        module: {
          rules: [
            {
              test: /\.txt$/,
              type: 'javascript/auto',
              use: [{ loader, options: { prefix: '>' } }],
            },
          ],
        },
      }),
  ]),
  (config) => {
    const out = require(path.join(config.output.path, 'main.js')).default;
    assert.equal(out.length, MANY);
    assert.equal(out[7], `>file 7 ${'x'.repeat(7)}`);
  },
);

await compare(
  'T2',
  `${MANY} requests through a resolver`,
  [
    ['native (C)', () => new NativePlugin({ path: lib('resolver_c') })],
    [
      'native (Go)',
      () =>
        new NativePlugin({
          path: lib('resolver_go'),
          options: { prefix: 'custom:' },
        }),
    ],
    ['js', () => new JsResolverPlugin()],
  ].map(([kind, plugin]) => [
    kind,
    (name) => manyConfig(name, './src/custom.js', { plugins: [plugin()] }),
  ]),
  (config) => {
    const out = require(path.join(config.output.path, 'main.js')).default;
    assert.equal(out.length, MANY);
    assert.equal(out[MANY - 1], MANY - 1);
  },
);

await compare(
  'T3',
  `graph report over ${MANY} modules`,
  [
    ['native', () => new NativePlugin({ path: lib('graph_report_rs') })],
    ['js', () => new JsGraphReportPlugin()],
    ['none (baseline)', null],
  ].map(([kind, plugin]) => [
    kind,
    (name) =>
      manyConfig(name, './src/custom.js', {
        plugins: [
          new NativePlugin({ path: lib('resolver_c') }),
          ...(plugin ? [plugin()] : []),
        ],
      }),
  ]),
  (config) => {
    const graphFile = path.join(config.output.path, 'graph.json');
    if (fs.existsSync(graphFile)) {
      const graph = JSON.parse(fs.readFileSync(graphFile, 'utf8'));
      assert.equal(graph.modules.length, MANY + 1);
    }
  },
);

// ---------------------------------------------------------------------------
console.log('\nSummary');
for (const [tier, name, status, ms] of results) {
  console.log(
    `  ${status.padEnd(4)} ${ms.toFixed(0).padStart(6)} ms  [${tier}] ${name}`,
  );
}
console.log('\nNative vs. JS (best of 3, whole build)');
for (const [name, ms] of Object.entries(timings)) {
  console.log(`  ${ms.toFixed(0).padStart(6)} ms  ${name}`);
}
fs.rmSync(tmp, { recursive: true, force: true });
process.exitCode = results.some(([, , s]) => s === 'FAIL') ? 1 : 0;
