import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeCrypto from "node:crypto";
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeTest from "node:test";

const realScript = NodePath.join(import.meta.dirname, "build-ferrum.ts");
const TRIPLE = "x86_64-unknown-linux-gnu";
const BINARY_BYTES = "fake-ferrum-binary";

const FAKE_CARGO = `#!/usr/bin/env node
const fs = require("node:fs");
const path = require("node:path");
const args = process.argv.slice(2);
fs.writeFileSync(process.env.FAKE_CARGO_LOG, JSON.stringify({ args, cwd: process.cwd(), env: process.env }));
const triple = args[args.indexOf("--target") + 1];
const exe = triple.includes("windows") ? "t3code-server.exe" : "t3code-server";
const targetDir = args.includes("--target-dir") ? args[args.indexOf("--target-dir") + 1] : path.join(process.cwd(), "target");
const dir = path.join(targetDir, triple, "release");
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(path.join(dir, exe), ${JSON.stringify(BINARY_BYTES)});
`;

const FAKE_RUSTUP = `#!/usr/bin/env node
require("node:fs").writeFileSync(process.env.FAKE_RUSTUP_LOG, JSON.stringify(process.argv.slice(2)));
`;

const tempDirs: string[] = [];
const scratch = () => {
  const dir = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "build-ferrum-"));
  tempDirs.push(dir);
  return dir;
};

NodeTest.afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    NodeChildProcess.spawnSync("rm", ["-rf", dir]);
  }
});

const pinFile = (migration: number) => `repo = "https://example.invalid/Ferrum"
commit = "03f0d9ecc42185aaffcfc894a5fec9ed752e7232"
contract = "0.1.13"
database_migration = ${migration}

[sha256]
`;

const toolchainFile = (channel: string) =>
  `[toolchain]\nchannel = "${channel}"\nprofile = "minimal"\n`;

function fixture(options: {
  pinMigration: number;
  checkoutMigration: number;
  referenceMigration?: number;
  toolchain?: string;
  ourToolchain?: string;
}) {
  const root = scratch();
  NodeFS.mkdirSync(NodePath.join(root, "scripts"));
  NodeFS.cpSync(realScript, NodePath.join(root, "scripts", "build-ferrum.ts"));
  NodeFS.writeFileSync(NodePath.join(root, "ferrum.pin.toml"), pinFile(options.pinMigration));

  const checkout = NodePath.join(root, "ferrum-checkout");
  NodeFS.mkdirSync(NodePath.join(checkout, "src", "statev2"), { recursive: true });
  NodeFS.writeFileSync(
    NodePath.join(checkout, "src", "environment.rs"),
    `pub const DATABASE_MIGRATION: i64 = ${options.checkoutMigration};\npub const SERVER_VERSION: &str = "0.1.13";\n`,
  );
  NodeFS.writeFileSync(
    NodePath.join(checkout, "src", "statev2", "reference_schema.sql"),
    [
      "CREATE TABLE effect_sql_migrations (migration_id INTEGER, name TEXT);",
      "INSERT INTO effect_sql_migrations (migration_id, name) VALUES (1, 'First');",
      "INSERT INTO effect_sql_migrations (migration_id, name) VALUES (2, 'Second''s');",
      ...Array.from(
        { length: (options.referenceMigration ?? options.checkoutMigration) - 2 },
        (_, i) =>
          `INSERT INTO effect_sql_migrations (migration_id, name) VALUES (${i + 3}, 'Migration${i + 3}');`,
      ),
      "INSERT INTO other (a) VALUES (120);",
      "",
    ].join("\n"),
  );

  if (options.toolchain) {
    NodeFS.writeFileSync(
      NodePath.join(checkout, "rust-toolchain.toml"),
      toolchainFile(options.toolchain),
    );
  }
  if (options.ourToolchain) {
    NodeFS.writeFileSync(
      NodePath.join(root, "rust-toolchain.toml"),
      toolchainFile(options.ourToolchain),
    );
  }

  const bin = NodePath.join(root, "bin");
  NodeFS.mkdirSync(bin);
  const rustup = NodePath.join(bin, "rustup");
  NodeFS.writeFileSync(rustup, FAKE_RUSTUP);
  NodeFS.chmodSync(rustup, 0o755);
  const rustupLog = NodePath.join(root, "rustup-log.json");
  const cargo = NodePath.join(bin, "cargo");
  NodeFS.writeFileSync(cargo, FAKE_CARGO);
  NodeFS.chmodSync(cargo, 0o755);

  const log = NodePath.join(root, "cargo-log.json");
  const run = (extraEnv: Record<string, string> = {}, args = ["--target", TRIPLE]) =>
    NodeChildProcess.spawnSync(
      process.execPath,
      [NodePath.join(root, "scripts", "build-ferrum.ts"), ...args],
      {
        encoding: "utf8",
        env: {
          ...process.env,
          PATH: `${bin}${NodePath.delimiter}${process.env.PATH}`,
          RUSTUP_TOOLCHAIN: undefined,
          FERRUM_TARGET_DIR: undefined,
          FERRUM_SOURCE_DIR: checkout,
          FAKE_CARGO_LOG: log,
          FAKE_RUSTUP_LOG: rustupLog,
          ...extraEnv,
        },
      },
    );
  return { root, log, rustupLog, run };
}

NodeTest.describe("build-ferrum", () => {
  NodeTest.it(
    "builds, copies the binary, prints its sha256 and writes the ledger when the migration matches",
    () => {
      const { root, log, run } = fixture({ pinMigration: 119, checkoutMigration: 119 });
      const result = run();
      NodeAssert.equal(result.status, 0, result.stderr);

      const call = JSON.parse(NodeFS.readFileSync(log, "utf8"));
      NodeAssert.deepEqual(call.args.slice(0, 5), [
        "build",
        "--release",
        "--locked",
        "--target",
        TRIPLE,
      ]);

      const copied = NodeFS.readFileSync(
        NodePath.join(root, "src-tauri", "binaries", `ferrum-${TRIPLE}`),
        "utf8",
      );
      NodeAssert.equal(copied, BINARY_BYTES);
      NodeAssert.ok(
        result.stdout.includes(NodeCrypto.createHash("sha256").update(BINARY_BYTES).digest("hex")),
      );

      const ledger = NodeFS.readFileSync(
        NodePath.join(root, "src-tauri", "src", "home", "ledger_pin.rs"),
        "utf8",
      );
      NodeAssert.match(ledger, /119/);
      NodeAssert.match(ledger, /\(1, "First"\)/);
      NodeAssert.match(ledger, /\(2, "Second's"\)/);
      NodeAssert.doesNotMatch(ledger, /\(120,/);
      NodeAssert.match(ledger, /PINNED_LATER_MIGRATIONS: &\[\(u32, &str\)\] = &\[\s*\];/);
      NodeAssert.match(ledger, /PINNED_MIGRATES_FROM: Option<u32> = None;/);
    },
  );

  NodeTest.it("records the oldest migration the pinned Ferrum migrates from", () => {
    const { root, run } = fixture({ pinMigration: 119, checkoutMigration: 119 });
    NodeFS.writeFileSync(
      NodePath.join(root, "ferrum-checkout", "src", "statev2", "migrate.rs"),
      "pub const OLDEST_MIGRATABLE: i64 = 1;\n",
    );
    const result = run();
    NodeAssert.equal(result.status, 0, result.stderr);
    const ledger = NodeFS.readFileSync(
      NodePath.join(root, "src-tauri", "src", "home", "ledger_pin.rs"),
      "utf8",
    );
    NodeAssert.match(ledger, /PINNED_MIGRATES_FROM: Option<u32> = Some\(1\);/);
  });

  NodeTest.it("builds nothing when the pinned Ferrum's migrator names no oldest migration", () => {
    const { root, log, run } = fixture({ pinMigration: 119, checkoutMigration: 119 });
    NodeFS.writeFileSync(
      NodePath.join(root, "ferrum-checkout", "src", "statev2", "migrate.rs"),
      "// moved\n",
    );
    const result = run();
    NodeAssert.notEqual(result.status, 0);
    NodeAssert.match(result.stderr, /OLDEST_MIGRATABLE/);
    NodeAssert.throws(() => NodeFS.readFileSync(log));
  });

  NodeTest.it("lists the later migrations the pinned Ferrum also opens", () => {
    const { root, run } = fixture({ pinMigration: 4, checkoutMigration: 4, referenceMigration: 2 });
    const checkout = NodePath.join(root, "ferrum-checkout");
    NodeFS.writeFileSync(
      NodePath.join(checkout, "src", "statev2.rs"),
      'const LATER_MIGRATIONS: [(i64, &str); 2] = [(3, "Third"), (4, "Fourth")];\n',
    );
    const result = run();
    NodeAssert.equal(result.status, 0, result.stderr);
    const ledger = NodeFS.readFileSync(
      NodePath.join(root, "src-tauri", "src", "home", "ledger_pin.rs"),
      "utf8",
    );
    const later = ledger.slice(ledger.indexOf("PINNED_LATER_MIGRATIONS"));
    NodeAssert.match(later, /\(3, "Third"\),\s*\(4, "Fourth"\)/);
  });

  NodeTest.it("rejects a checkout with the right schema but the wrong server version", () => {
    const { root, log, run } = fixture({ pinMigration: 185, checkoutMigration: 185 });
    NodeFS.writeFileSync(
      NodePath.join(root, "ferrum.pin.toml"),
      pinFile(185).replace("0.1.13", "0.1.18"),
    );
    const result = run();
    NodeAssert.notEqual(result.status, 0);
    NodeAssert.match(result.stderr, /server version 0\.1\.13 .* contract 0\.1\.18/);
    NodeAssert.ok(!NodeFS.existsSync(log));
    NodeAssert.ok(
      !NodeFS.existsSync(NodePath.join(root, "src-tauri", "src", "home", "ledger_pin.rs")),
    );
  });

  NodeTest.it("accepts a server version written inline in older descriptors", () => {
    const { root, run } = fixture({ pinMigration: 119, checkoutMigration: 119 });
    NodeFS.writeFileSync(
      NodePath.join(root, "ferrum-checkout", "src", "environment.rs"),
      'pub const DATABASE_MIGRATION: i64 = 119;\njson!({"serverVersion":"0.1.13"})\n',
    );
    const result = run();
    NodeAssert.equal(result.status, 0, result.stderr);
  });

  NodeTest.it("refuses an incomplete ledger before replacing the desktop preflight data", () => {
    const { root, log, run } = fixture({ pinMigration: 185, checkoutMigration: 185 });
    const schema = NodePath.join(root, "ferrum-checkout", "src", "statev2", "reference_schema.sql");
    NodeFS.writeFileSync(
      schema,
      NodeFS.readFileSync(schema, "utf8").replace("(134, 'Migration134')", "(135, 'Migration134')"),
    );
    const result = run();
    NodeAssert.notEqual(result.status, 0);
    NodeAssert.match(result.stderr, /complete migration ledger from 1 through 185/);
    NodeAssert.ok(!NodeFS.existsSync(log));
    NodeAssert.ok(
      !NodeFS.existsSync(NodePath.join(root, "src-tauri", "src", "home", "ledger_pin.rs")),
    );
  });

  NodeTest.it("refuses an oldest migratable level outside the reference ledger", () => {
    const { root, log, run } = fixture({ pinMigration: 185, checkoutMigration: 185 });
    NodeFS.writeFileSync(
      NodePath.join(root, "ferrum-checkout", "src", "statev2", "migrate.rs"),
      "pub const OLDEST_MIGRATABLE: i64 = 186;\n",
    );
    const result = run();
    NodeAssert.notEqual(result.status, 0);
    NodeAssert.match(result.stderr, /OLDEST_MIGRATABLE 186/);
    NodeAssert.ok(!NodeFS.existsSync(log));
  });

  NodeTest.it(
    "names both numbers and builds nothing when the checkout migration differs from the pin",
    () => {
      const { root, log, run } = fixture({ pinMigration: 119, checkoutMigration: 120 });
      const result = run();
      NodeAssert.notEqual(result.status, 0);
      NodeAssert.match(result.stderr, /119/);
      NodeAssert.match(result.stderr, /120/);
      NodeAssert.throws(() => NodeFS.readFileSync(log));
      NodeAssert.throws(() =>
        NodeFS.readFileSync(NodePath.join(root, "src-tauri", "src", "home", "ledger_pin.rs")),
      );
    },
  );

  NodeTest.it("hides T3CODE_BUILD_* variables from the cargo child", () => {
    const { log, run } = fixture({ pinMigration: 119, checkoutMigration: 119 });
    const result = run({ T3CODE_BUILD_RELAY_URL: "https://relay.invalid", KEEP_ME: "yes" });
    NodeAssert.equal(result.status, 0, result.stderr);
    const { env } = JSON.parse(NodeFS.readFileSync(log, "utf8"));
    NodeAssert.equal(env.T3CODE_BUILD_RELAY_URL, undefined);
    NodeAssert.equal(env.KEEP_ME, "yes");
  });

  NodeTest.it("builds into FERRUM_TARGET_DIR when it is set", () => {
    const { root, log, run } = fixture({ pinMigration: 119, checkoutMigration: 119 });
    const targetDir = NodePath.join(root, "shared-target");
    const result = run({ FERRUM_TARGET_DIR: targetDir });
    NodeAssert.equal(result.status, 0, result.stderr);
    const call = JSON.parse(NodeFS.readFileSync(log, "utf8"));
    NodeAssert.deepEqual(call.args.slice(5, 7), ["--target-dir", targetDir]);
    NodeAssert.ok(NodeFS.existsSync(NodePath.join(targetDir, TRIPLE, "release", "t3code-server")));
    const copied = NodeFS.readFileSync(
      NodePath.join(root, "src-tauri", "binaries", `ferrum-${TRIPLE}`),
      "utf8",
    );
    NodeAssert.equal(copied, BINARY_BYTES);
  });

  NodeTest.it("appends .exe for windows targets", () => {
    const { root, run } = fixture({ pinMigration: 119, checkoutMigration: 119 });
    const result = run({}, ["--target", "x86_64-pc-windows-msvc"]);
    NodeAssert.equal(result.status, 0, result.stderr);
    const copied = NodeFS.readFileSync(
      NodePath.join(root, "src-tauri", "binaries", "ferrum-x86_64-pc-windows-msvc.exe"),
      "utf8",
    );
    NodeAssert.equal(copied, BINARY_BYTES);
  });

  NodeTest.it("builds through cargo-xwin when --runner xwin is given", () => {
    const { root, log, run } = fixture({ pinMigration: 119, checkoutMigration: 119 });
    const result = run({}, ["--target", "x86_64-pc-windows-msvc", "--runner", "xwin"]);
    NodeAssert.equal(result.status, 0, result.stderr);
    const call = JSON.parse(NodeFS.readFileSync(log, "utf8"));
    NodeAssert.deepEqual(call.args.slice(0, 6), [
      "xwin",
      "build",
      "--release",
      "--locked",
      "--target",
      "x86_64-pc-windows-msvc",
    ]);
    NodeAssert.ok(
      NodeFS.existsSync(
        NodePath.join(root, "src-tauri", "binaries", "ferrum-x86_64-pc-windows-msvc.exe"),
      ),
    );
  });

  NodeTest.it(
    "installs and builds with the toolchain Ferrum pins, overriding the one on PATH",
    () => {
      const { log, rustupLog, run } = fixture({
        pinMigration: 119,
        checkoutMigration: 119,
        toolchain: "1.100.1",
        ourToolchain: "1.100.1",
      });
      const result = run({ RUSTUP_TOOLCHAIN: "stable" });
      NodeAssert.equal(result.status, 0, result.stderr);
      NodeAssert.deepEqual(JSON.parse(NodeFS.readFileSync(rustupLog, "utf8")), [
        "toolchain",
        "install",
        "1.100.1",
        "--profile",
        "minimal",
        "--target",
        TRIPLE,
      ]);
      NodeAssert.equal(
        JSON.parse(NodeFS.readFileSync(log, "utf8")).env.RUSTUP_TOOLCHAIN,
        "1.100.1",
      );
    },
  );

  NodeTest.it("leaves the toolchain alone when Ferrum pins none", () => {
    const { log, rustupLog, run } = fixture({ pinMigration: 119, checkoutMigration: 119 });
    const result = run();
    NodeAssert.equal(result.status, 0, result.stderr);
    NodeAssert.throws(() => NodeFS.readFileSync(rustupLog));
    NodeAssert.equal(JSON.parse(NodeFS.readFileSync(log, "utf8")).env.RUSTUP_TOOLCHAIN, undefined);
  });

  NodeTest.it(
    "names both channels and builds nothing when Ferrum's toolchain differs from ours",
    () => {
      const { log, run } = fixture({
        pinMigration: 119,
        checkoutMigration: 119,
        toolchain: "1.95.0",
        ourToolchain: "1.100.1",
      });
      const result = run();
      NodeAssert.notEqual(result.status, 0);
      NodeAssert.match(result.stderr, /1\.95\.0/);
      NodeAssert.match(result.stderr, /1\.100\.1/);
      NodeAssert.throws(() => NodeFS.readFileSync(log));
    },
  );
});
