import * as NodeServices from "@effect/platform-node/NodeServices";
import { assert, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Path from "effect/Path";
import * as Schema from "effect/Schema";
import * as Stream from "effect/Stream";
import { ChildProcess, ChildProcessSpawner } from "effect/process";
import * as NodeModule from "node:module";

// oxlint is only a transitive dependency (via vite-plus), so its bin placement
// varies by package manager: pnpm hoists it into the virtual store, while
// other layouts expose vite-plus's LSP-only wrapper instead. Resolve the real
// package through vite-plus rather than hardcoding either layout, and do it at
const oxlintPackageJsonPath = NodeModule.createRequire(
  NodeModule.createRequire(import.meta.url).resolve("vite-plus/package.json"),
).resolve("oxlint/package.json");

class OxlintFixtureFailure extends Schema.TaggedError<OxlintFixtureFailure>()(
  "OxlintFixtureFailure",
  {
    exitCode: Schema.Number,
    stdout: Schema.String,
    stderr: Schema.String,
  },
) {
  override get message() {
    return `oxlint did not produce a JSON report (exit code ${this.exitCode})\n${this.stdout}\n${this.stderr}`;
  }
}

class OxlintFixtureExpectedFailure extends Schema.TaggedError<OxlintFixtureExpectedFailure>()(
  "OxlintFixtureExpectedFailure",
  { ruleName: Schema.String, output: Schema.String },
) {
  override get message() {
    return `Expected oxlint to report a failure for rule ${this.ruleName}, but it passed.\n${this.output}`;
  }
}

class OxlintFixtureUnexpectedFailure extends Schema.TaggedError<OxlintFixtureUnexpectedFailure>()(
  "OxlintFixtureUnexpectedFailure",
  { ruleName: Schema.String, output: Schema.String },
) {
  override get message() {
    return `Expected oxlint to pass for rule ${this.ruleName}, but it reported errors.\n${this.output}`;
  }
}

const encodeOxlintConfig = Schema.encodeEffect(Schema.fromJsonString(Schema.Unknown));

const OxlintReport = Schema.Struct({
  diagnostics: Schema.Array(
    Schema.Struct({
      message: Schema.String,
      code: Schema.optional(Schema.String),
      severity: Schema.String,
      filename: Schema.String,
      help: Schema.optional(Schema.String),
    }),
  ),
});
const decodeOxlintReport = Schema.decodeUnknownEffect(Schema.fromJsonString(OxlintReport));

/** What oxlint reported for one fixture. */
interface CaseResult {
  readonly hasErrors: boolean;
  /** One block per diagnostic: severity, rule code, message and help. */
  readonly output: string;
}

interface RuleHarness {
  readonly valid: (name: string, source: string) => void;
  readonly invalid: (name: string, source: string, assertion?: (output: string) => void) => void;
}

interface RuleHarnessOptions {
  readonly filename?: string;
  readonly ruleOptions?: ReadonlyArray<unknown>;
}

const collectStreamAsString = <E>(stream: Stream.Stream<Uint8Array, E>): Effect.Effect<string, E> =>
  stream.pipe(
    Stream.decodeText(),
    Stream.runFold(
      () => "",
      (acc, chunk) => acc + chunk,
    ),
  );

const spawnAndCollectOutput = Effect.fnUntraced(function* (command: ChildProcess.Command) {
  const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
  const child = yield* spawner.spawn(command);

  const [stdout, stderr, exitCode] = yield* Effect.all(
    [
      collectStreamAsString(child.stdout),
      collectStreamAsString(child.stderr),
      child.exitCode.pipe(Effect.map(Number)),
    ],
    { concurrency: "unbounded" },
  );

  return { exitCode, stdout, stderr };
}, Effect.scoped);

/**
 * The fixtures one harness registers, linted together. Starting oxlint and loading the plugin
 * takes about a second, so one oxlint run covers every case of the harness: the first test to
 * run lints them all, and each test then checks the diagnostics of its own file.
 */
class FixtureBatch {
  private readonly ruleName: string;
  private readonly options: RuleHarnessOptions;
  private readonly sources: Array<string> = [];
  private results: Promise<ReadonlyArray<CaseResult>> | undefined;

  constructor(ruleName: string, options: RuleHarnessOptions) {
    this.ruleName = ruleName;
    this.options = options;
  }

  /** Registers a fixture and returns its index. Tests register while vitest collects them. */
  add(source: string): number {
    if (this.results) {
      throw new Error(`${this.ruleName}: a fixture was registered after the batch ran`);
    }
    this.sources.push(source);
    return this.sources.length - 1;
  }

  result(index: number): Effect.Effect<CaseResult> {
    this.results ??= Effect.runPromise(this.lintAll().pipe(Effect.provide(NodeServices.layer)));
    const results = this.results;
    return Effect.promise(() => results).pipe(Effect.map((all) => all[index]!));
  }

  private lintAll() {
    const { ruleName, options, sources } = this;
    return Effect.gen(function* () {
      const fs = yield* FileSystem.FileSystem;
      const path = yield* Path.Path;
      const fixtureDir = yield* fs.makeTempDirectoryScoped({ prefix: "t3code-oxlint-" });
      const configPath = path.join(fixtureDir, ".oxlintrc.json");
      const repoRoot = path.join(import.meta.dirname, "..", "..");
      const oxlintBin = path.join(path.dirname(oxlintPackageJsonPath), "bin", "oxlint");
      const pluginPath = path.join(repoRoot, "oxlint-plugin-t3code", "index.ts");

      yield* fs.writeFileString(
        configPath,
        yield* encodeOxlintConfig({
          jsPlugins: [{ name: "t3code", specifier: pluginPath }],
          rules: { [ruleName]: ["error", ...(options.ruleOptions ?? [])] },
        }),
      );
      // Each case gets its own directory so every fixture keeps the configured file name.
      const sourcePaths: Array<string> = [];
      for (const [index, source] of sources.entries()) {
        const sourcePath = path.join(fixtureDir, `case-${index}`, options.filename ?? "fixture.ts");
        yield* fs.makeDirectory(path.dirname(sourcePath), { recursive: true });
        yield* fs.writeFileString(sourcePath, source);
        sourcePaths.push(sourcePath);
      }

      // Run through the current Node binary: oxlint's bin is an extensionless
      // shebang script, which Windows cannot spawn directly and which would
      // otherwise pick up whatever node is first on PATH.
      const output = yield* spawnAndCollectOutput(
        ChildProcess.make(
          process.execPath,
          [oxlintBin, "--config", configPath, "--format", "json", ...sourcePaths],
          { cwd: repoRoot },
        ),
      );
      const failure = new OxlintFixtureFailure(output);
      // Exit code 1 only means that some fixture has errors; anything else is oxlint failing.
      if (output.exitCode !== 0 && output.exitCode !== 1) return yield* failure;
      const report = yield* decodeOxlintReport(output.stdout).pipe(Effect.mapError(() => failure));

      return sourcePaths.map((sourcePath): CaseResult => {
        const diagnostics = report.diagnostics.filter(
          (diagnostic) => path.resolve(repoRoot, diagnostic.filename) === sourcePath,
        );
        return {
          hasErrors: diagnostics.some((diagnostic) => diagnostic.severity === "error"),
          output: diagnostics
            .map((diagnostic) =>
              [
                `${diagnostic.severity} ${diagnostic.code ?? ""}: ${diagnostic.message}`,
                ...(diagnostic.help ? [`help: ${diagnostic.help}`] : []),
              ].join("\n"),
            )
            .join("\n"),
        };
      });
    }).pipe(Effect.scoped, Effect.orDie);
  }
}

export const createOxlintRuleHarness = (
  ruleName: string,
  options: RuleHarnessOptions = {},
): RuleHarness => {
  const [pluginName, shortRuleName] = ruleName.split("/");
  const diagnosticRuleName =
    pluginName && shortRuleName ? `${pluginName}\\(${shortRuleName}\\)` : ruleName;
  const test = it.layer(NodeServices.layer);
  const batch = new FixtureBatch(ruleName, options);

  return {
    valid(name, source) {
      const index = batch.add(source);
      test(name, (it) => {
        it.effect("passes", () =>
          batch
            .result(index)
            .pipe(
              Effect.flatMap(({ hasErrors, output }) =>
                hasErrors
                  ? Effect.fail(new OxlintFixtureUnexpectedFailure({ ruleName, output }))
                  : Effect.void,
              ),
            ),
        );
      });
    },
    invalid(name, source, assertion) {
      const index = batch.add(source);
      test(name, (it) => {
        it.effect("reports the rule diagnostic", () =>
          batch.result(index).pipe(
            Effect.flatMap(({ hasErrors, output }) =>
              hasErrors
                ? Effect.sync(() => {
                    assert.match(output, new RegExp(diagnosticRuleName));
                    assertion?.(output);
                  })
                : Effect.fail(new OxlintFixtureExpectedFailure({ ruleName, output })),
            ),
          ),
        );
      });
    },
  };
};
