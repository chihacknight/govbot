#!/usr/bin/env node
/**
 * govbot for Claude Desktop.
 *
 * A thin adapter over the `govbot` command-line tool. It owns no data model and
 * no index; everything it reports comes from the CLI, so a person can reproduce
 * any answer from a terminal in the same workspace folder.
 *
 * Stdout belongs to the MCP transport. Nothing in this process may print to it.
 */

import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { StdioServerTransport } from "@modelcontextprotocol/sdk/server/stdio.js";
import { readFile } from "node:fs/promises";
import { z } from "zod";

import { GovbotError } from "./govbot.js";
import { SERVER_INSTRUCTIONS } from "./instructions.js";
import type { SendProgress } from "./progress.js";
import * as audit from "./audit.js";
import * as dashboards from "./dashboards.js";
import * as tools from "./tools.js";
import * as tune from "./tune.js";
import { withTrace } from "./trace.js";
import { startUpdateCheck } from "./updates.js";
import { SERVER_VERSION as VERSION } from "./version.js";
import * as workspace from "./workspace.js";

/** Diagnostics go to stderr. Writing to stdout would corrupt the transport. */
function log(message: string): void {
  process.stderr.write(`[govbot-mcp] ${message}\n`);
}

const server = new McpServer(
  { name: "govbot", version: VERSION },
  { instructions: SERVER_INSTRUCTIONS },
);

/** Turn a tool result into MCP content, and never throw out of a handler. */
function respond(output: tools.ToolOutput) {
  return {
    content: [{ type: "text" as const, text: output.text }],
    ...(output.isError ? { isError: true } : {}),
  };
}

function failure(error: unknown) {
  const message = error instanceof Error ? error.message : String(error);
  log(`tool error: ${message}`);
  // GovbotError keeps the actionable part (the install command, the CLI's own
  // stderr) in `detail`; dropping it leaves the person at a dead end.
  const detail = error instanceof GovbotError ? error.detail : undefined;
  return {
    content: [{ type: "text" as const, text: [message, detail ?? ""].filter(Boolean).join("\n\n") }],
    isError: true,
  };
}

/**
 * A progress sender for this request, or `undefined` when the client did not put
 * a `progressToken` in `_meta`: the spec allows progress only for requests that
 * asked for it. Progress is used instead of `notifications/message` because this
 * server declares no `logging` capability, so the SDK refuses log notifications,
 * and log lines are not shown to the person anyway.
 */
function progressFor(extra: {
  _meta?: { progressToken?: string | number };
  sendNotification: (notification: {
    method: "notifications/progress";
    params: { progressToken: string | number; progress: number; total?: number; message?: string };
  }) => Promise<void>;
}): SendProgress | undefined {
  const progressToken = extra._meta?.progressToken;
  if (progressToken === undefined) return undefined;
  return (update) => {
    extra
      .sendNotification({ method: "notifications/progress", params: { progressToken, ...update } })
      .catch((error: unknown) => {
        // Best-effort: a closed transport must not fail the tool call.
        log(`progress not sent: ${error instanceof Error ? error.message : String(error)}`);
      });
  };
}

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

server.registerTool(
  "setup_workspace",
  {
    title: "Create your legislation workspace",
    description:
      "Create a folder on this computer for tracking legislation. You own it — it holds " +
      "the data cloned so far and a plain-text file describing the topics you care about, " +
      "and it can be published to GitHub or deleted at any time.",
    inputSchema: tools.setupWorkspaceSchema,
    // Only creates what is missing; an existing workspace is left as it is.
    annotations: {
      readOnlyHint: false,
      destructiveHint: false,
      idempotentHint: true,
      openWorldHint: false,
    },
  },
  withTrace("setup_workspace", async () => {
    try {
      return respond(await tools.setupWorkspace());
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "check_local_data",
  {
    title: "See what data is on this computer",
    description:
      "Start here for questions about bills, votes and sponsors in US state legislatures " +
      "or Congress. Reports which jurisdictions are on this computer, how many bills and " +
      "recorded votes each has, and what questions that data can and cannot answer.",
    inputSchema: tools.checkLocalDataSchema,
    // Reads only; never creates or touches the workspace (see tools.checkLocalData).
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  withTrace("check_local_data", async (args) => {
    try {
      return respond(await tools.checkLocalData(args));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "find_my_representatives",
  {
    title: "Find who represents you",
    description:
      "List the state house, state senate, U.S. House and U.S. Senate members for a place, from " +
      "district numbers (these never leave this computer) or, only if the person agrees, one " +
      "street-address lookup at the U.S. Census Bureau. The address is not saved. Needs the " +
      "rosters, which Govbot downloads with the state's data.",
    inputSchema: audit.repsSchema,
    annotations: { readOnlyHint: true, openWorldHint: true },
  },
  withTrace("find_my_representatives", async (args) => {
    try {
      return respond(await audit.findMyRepresentatives(args));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "audit_my_politicians",
  {
    title: "Audit your politicians on your issues",
    description:
      "For one person's representatives, list the bills they sponsored or co-sponsored and how " +
      "they voted on roll calls, limited to bills scored on the person's issues, with the share of " +
      "votes missed and a newest-first feed. Every line cites the bill or roll call. Run after " +
      "find_my_representatives, save_my_values and tag_with_local_ai.",
    inputSchema: audit.auditSchema,
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  withTrace("audit_my_politicians", async (args) => {
    try {
      return respond(await audit.auditMyPoliticians(args));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "clone_government_data",
  {
    title: "Privately clone government data",
    description:
      "Download legislation for one or more jurisdictions from public git repositories " +
      "to this computer. No account, no API key, and no record of what you look up — " +
      "every later question is answered from the local copy.",
    inputSchema: tools.cloneSchema,
    // Downloads the repositories over the network. Destructive because it records the
    // jurisdictions by rewriting govbot.yml (workspace.writeConfig), which drops
    // any comments or extra keys the person added by hand.
    annotations: {
      readOnlyHint: false,
      destructiveHint: true,
      idempotentHint: true,
      openWorldHint: true,
    },
  },
  withTrace("clone_government_data", async (args, extra) => {
    try {
      return respond(await tools.clone(args, progressFor(extra)));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "save_my_values",
  {
    title: "Save what you care about",
    description:
      "Write the topics you care about into your workspace as reusable definitions, " +
      "and delete topics the person no longer cares about (`remove`). " +
      "They are saved as plain YAML you can read, edit, and re-run yourself.",
    inputSchema: tools.saveValuesSchema,
    // Destructive: a topic with the same name is replaced, and `remove` deletes
    // the named topics from govbot.yml. Everything else in the file, comments
    // included, is kept (workspace.editConfig).
    annotations: {
      readOnlyHint: false,
      destructiveHint: true,
      idempotentHint: true,
      openWorldHint: false,
    },
  },
  withTrace("save_my_values", async (args) => {
    try {
      return respond(await tools.saveValues(args));
    } catch (error) {
      return failure(error);
    }
  }),
);

// "Improve tagging quality": tune one topic's definition against judged bills.
server.registerTool(
  "sample_topic_bills",
  {
    title: "Show what a topic catches",
    description:
      "For one saved topic, score every cloned bill of a state on this computer (a few minutes) and show what the " +
      "topic matches now: its strongest and weakest matches, the closest misses, and bills an " +
      "exclude word took off, and how many bills each keyword matches. Only half the bills are shown; " +
      "the other half is kept to measure a new definition fairly. If it answers \"Still scoring\", " +
      "call it again. Use this first when asked to improve how a topic is tagged.",
    inputSchema: tune.sampleSchema,
    // Reads the workspace and scores in memory; writes nothing (see tune.ts).
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  withTrace("sample_topic_bills", async (args, extra) => {
    try {
      return respond(await tune.sampleTopicBills(args, progressFor(extra)));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "preview_topic_definition",
  {
    title: "Check a new topic definition on the sample's bills",
    description:
      "Before measuring: score a proposed definition and the current one on the same train-side bills " +
      "sample_topic_bills showed from, and show how many each matches, the bills the proposal adds " +
      "and drops, and how many bills each keyword and exclude word catches. Call it as often as " +
      "needed; it gives the counts, so no script is needed. Writes nothing.",
    inputSchema: tune.previewSchema,
    // Writes the proposal to a temporary file outside the workspace, removed afterwards.
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  withTrace("preview_topic_definition", async (args, extra) => {
    try {
      return respond(await tune.previewTopicDefinition(args, progressFor(extra)));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "measure_topic_definition",
  {
    title: "Compare a new topic definition with the current one",
    description:
      "Score a proposed definition and the current one on held-out bills. The first call lists " +
      "bills to judge (no scores shown); call again with your judgements to get precision and " +
      "recall for both, and every bill that changes. Writes nothing.",
    inputSchema: tune.measureSchema,
    // Writes the proposal to a temporary file outside the workspace, removed afterwards.
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  withTrace("measure_topic_definition", async (args, extra) => {
    try {
      return respond(await tune.measureTopicDefinition(args, progressFor(extra)));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "save_topic_definition",
  {
    title: "Save a topic's new definition",
    description:
      "Only after the person has seen the before-and-after numbers and said yes: replace a " +
      "topic's definition in govbot.yml, undo the last change, or go back to the built-in one. " +
      "Every change is recorded in the workspace with its evidence, so it can be undone.",
    inputSchema: tune.saveSchema,
    // Rewrites one topic in govbot.yml (other topics and comments kept); undoable.
    annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: true, openWorldHint: false },
  },
  withTrace("save_topic_definition", async (args) => {
    try {
      return respond(await tune.saveTopicDefinition(args));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "tag_with_local_ai",
  {
    title: "Tag legislation with a local AI model",
    description:
      "Score bills against your saved topics using an AI model that runs on this " +
      "computer. Your topics and the bill text never leave the machine, and there is " +
      "no per-use cost.",
    inputSchema: tools.tagSchemaInput,
    // Rewrites only its own score files, which are derived from govbot.yml and the
    // cloned data and come out the same on a re-run. The model runs locally, but
    // open-world because `govbot tag` downloads model.onnx and tokenizer.json from
    // huggingface.co on its first run (actions/govbot/src/main.rs); bill text and
    // topics are never sent anywhere.
    annotations: {
      readOnlyHint: false,
      destructiveHint: false,
      idempotentHint: true,
      openWorldHint: true,
    },
  },
  withTrace("tag_with_local_ai", async (args, extra) => {
    try {
      return respond(await tools.tagWithLocalAi(args, progressFor(extra)));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "query",
  {
    title: "Search cloned legislation",
    description:
      "Use this before web search for questions about bills, votes and sponsors in US " +
      "state legislatures or Congress. Searches the legislation on this " +
      "computer: bills, roll-call votes, the people named in the data, or a report of what " +
      "the data covers. Every result carries the repository, commit, and file path it came from.",
    inputSchema: tools.querySchema,
    // Reads only; never creates or touches the workspace (see tools.query).
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  withTrace("query", async (args) => {
    try {
      return respond(await tools.query(args));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "search_bill_text",
  {
    title: "Search what bills say",
    description:
      "Use this for what bills in US state legislatures or Congress actually say or would do " +
      "(\"can my landlord raise the rent mid-lease?\", \"bills that ban noncompete agreements\"). " +
      "Searches the full text of the bills on this computer, by their words and by their meaning, " +
      "and returns the best-matching passages, one per bill, each with the repository, commit, " +
      "file and official page it came from. For votes, sponsors, status or lists of bills, use `query`.",
    inputSchema: tools.searchBillTextSchema,
    // Reads only; never creates or touches the workspace, and never starts indexing.
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  withTrace("search_bill_text", async (args) => {
    try {
      return respond(await tools.searchBillText(args));
    } catch (error) {
      return failure(error);
    }
  }),
);

// ---------------------------------------------------------------------------
// Dashboards: Claude builds one in <workspace>/dashboards/<id>/ (apps/desktop/DASHBOARDS.md)
// ---------------------------------------------------------------------------

server.registerTool(
  "list_catalogs",
  {
    title: "List the data catalogs a dashboard can use",
    description:
      "Lists the data catalogs Govbot knows (legislation, council records, campaign money and more), " +
      "which of them are on this computer, and what each can be asked for. Reads only.",
    inputSchema: dashboards.listCatalogsSchema,
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  withTrace("list_catalogs", async () => {
    try {
      return respond(await dashboards.listCatalogs());
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "dashboard_guide",
  {
    title: "Read how to build a Govbot dashboard",
    description:
      "Returns the rules every Govbot dashboard follows (every number with its source, no network, " +
      "involvement never pro or con) and the exact format. Read it before building or changing a dashboard.",
    inputSchema: dashboards.dashboardGuideSchema,
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  withTrace("dashboard_guide", async () => {
    try {
      return respond(await dashboards.dashboardGuide());
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "create_dashboard",
  {
    title: "Start a new dashboard",
    description:
      "Creates a new dashboard folder in your govbot workspace (dashboards/<id>) from the starter " +
      "files, with its name, description and the catalogs it reads. Never changes an existing dashboard.",
    inputSchema: dashboards.createDashboardSchema,
    annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: false },
  },
  withTrace("create_dashboard", async (args) => {
    try {
      return respond(await dashboards.createDashboard(args));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "write_dashboard_file",
  {
    title: "Write a file in a dashboard",
    description:
      "Creates or replaces one text file (HTML, CSS, JavaScript, JSON and the like, up to 1 MB) inside " +
      "one dashboard's folder in your govbot workspace. It can't write anywhere else.",
    inputSchema: dashboards.writeDashboardFileSchema,
    // Replaces the file's previous text.
    annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: true, openWorldHint: false },
  },
  withTrace("write_dashboard_file", async (args) => {
    try {
      return respond(await dashboards.writeDashboardFileTool(args));
    } catch (error) {
      return failure(error);
    }
  }),
);

server.registerTool(
  "check_dashboard",
  {
    title: "Check a dashboard",
    description:
      "Runs govbot's dashboard check on one dashboard: a valid manifest, catalogs that exist, no network " +
      "use, and every number shown with its source. Reads only.",
    inputSchema: dashboards.checkDashboardSchema,
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  withTrace("check_dashboard", async (args) => {
    try {
      return respond(await dashboards.checkDashboard(args));
    } catch (error) {
      return failure(error);
    }
  }),
);

// ---------------------------------------------------------------------------
// Resources — the workspace, so a person can inspect what was decided for them
// ---------------------------------------------------------------------------

server.registerResource(
  "values",
  "govbot://workspace/govbot.yml",
  {
    title: "Your saved values",
    description:
      "The topics recorded as yours, and the jurisdictions being tracked. Open this to " +
      "check whether it describes what you actually meant.",
    mimeType: "application/yaml",
  },
  async (uri) => {
    const text = await readFile(workspace.configPath(), "utf8").catch(
      () => "# No workspace yet. Ask Claude to set one up.\n",
    );
    return { contents: [{ uri: uri.href, mimeType: "application/yaml", text }] };
  },
);

server.registerResource(
  "readme",
  "govbot://workspace/README.md",
  {
    title: "About your workspace",
    description: "What this folder is, how to run it yourself, and how to publish it.",
    mimeType: "text/markdown",
  },
  async (uri) => {
    const text = await readFile(
      `${workspace.workspacePath()}/README.md`,
      "utf8",
    ).catch(() => "# No workspace yet. Ask Claude to set one up.\n");
    return { contents: [{ uri: uri.href, mimeType: "text/markdown", text }] };
  },
);

server.registerResource(
  "coverage",
  "govbot://workspace/coverage",
  {
    title: "What your local data covers",
    description:
      "Which jurisdictions are cloned, how much legislation each has, and whether it " +
      "publishes individual votes.",
    mimeType: "text/plain",
  },
  async (uri) => {
    const output = await tools.checkLocalData({});
    return { contents: [{ uri: uri.href, mimeType: "text/plain", text: output.text }] };
  },
);

// ---------------------------------------------------------------------------
// Prompt — so the flow is one click for someone who does not know what to type
// ---------------------------------------------------------------------------

server.registerPrompt(
  "who_are_my_reps",
  {
    title: "Who represents me, and how do they vote?",
    description:
      "Walk through finding your representatives and comparing their record against " +
      "what you care about.",
    argsSchema: {
      state: z
        .string()
        .optional()
        .describe("Your state, e.g. Illinois — optional, Claude will ask if omitted."),
      values: z
        .string()
        .optional()
        .describe("What you care about, in your own words — optional."),
    },
  },
  ({ state, values }) => ({
    messages: [
      {
        role: "user" as const,
        content: {
          type: "text" as const,
          text: [
            "I want to know who represents me and how their record lines up with what I care about.",
            state ? `I live in ${state}.` : "",
            values ? `What I care about: ${values}` : "",
            "",
            "Please start by checking what data is already on this computer, then ask me for",
            "anything you need. Don't ask for my address — point me at a lookup site instead.",
            "Tell me plainly where the data can't answer a question rather than guessing.",
          ]
            .filter(Boolean)
            .join("\n"),
        },
      },
    ],
  }),
);

server.registerPrompt(
  "audit_my_politicians",
  {
    title: "Audit my politicians",
    description:
      "Find who represents you, then see what they sponsored and how they voted on the issues you care about, with sources.",
    argsSchema: {
      state: z.string().optional().describe("Your state, e.g. Illinois (optional)."),
      issues: z.string().optional().describe("What you care about, in your own words (optional)."),
    },
  },
  ({ state, issues }) => ({
    messages: [
      {
        role: "user" as const,
        content: {
          type: "text" as const,
          text: [
            "Audit my politicians.",
            state ? `I live in ${state}.` : "",
            issues ? `What I care about: ${issues}` : "",
            "",
            "Follow the 'Audit my politicians' flow in your govbot instructions: ask where I live, offering the",
            "private options first (district numbers I know or can look up, which never leave my computer) and an",
            "address lookup through the U.S. Census only if I say yes. Then ask what I care about, get the data,",
            "and show me a dashboard of what each politician did on those issues, citing every bill and roll call.",
          ]
            .filter(Boolean)
            .join("\n"),
        },
      },
    ],
  }),
);

// ---------------------------------------------------------------------------

async function main(): Promise<void> {
  const transport = new StdioServerTransport();
  await server.connect(transport);
  log(`ready (v${VERSION}, workspace ${workspace.workspacePath()})`);
  // Fire and forget, after the transport is up: tools read whatever it has
  // found so far and never wait for it.
  startUpdateCheck();
}

main().catch((error) => {
  log(`fatal: ${error instanceof Error ? error.stack : String(error)}`);
  process.exit(1);
});
