<div class="gb-landing" data-up="../">

<section class="gl-pagehead">
<div class="gl-wrap">
<h1 class="gl-h1">About <span class="gl-accent">Govbot</span></h1>
<p class="gl-lede">Govbot is an open-source project of Chi Hack Night that turns every U.S. legislature's activity into open data anyone can clone, query and build on.</p>
<div class="gl-btns"><a class="gl-btn gl-btn-ghost" href="#how">How it works</a><a class="gl-btn gl-btn-ghost" href="#history">History</a><a class="gl-btn gl-btn-ghost" href="#contribute">Contribute</a><a class="gl-btn gl-btn-ghost" href="#faq">Questions</a></div>
</div>
</section>

<section id="how" class="gl-sec">
<div class="gl-wrap">
<div class="gl-sec-intro"><h2 class="gl-h2">How it works</h2><p class="gl-sub">Legislative data is hard to parse, track and organize. Govbot does that work in the open, every day, so anyone can use the result.</p></div>
<div class="gw-pipeline" role="img" aria-label="Government sources, then Govbot pipelines, then validate and normalize, then AI topic tagging, then open data, then your dashboards">
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 9l9-5 9 5"/><path d="M4 9v10h16V9"/><path d="M8 19v-6M12 19v-6M16 19v-6"/></svg><h3 class="gl-h3">Government sources</h3><p>50+ legislatures, agencies and election boards — the official record.</p></div>
<div class="gw-arrow" aria-hidden="true">→</div>
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="3.2"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.5 5.5l2 2M16.5 16.5l2 2M18.5 5.5l-2 2M7.5 16.5l-2 2"/></svg><h3 class="gl-h3">Govbot pipelines</h3><p>Automated scrapers pull the data twice a day on GitHub Actions.</p></div>
<div class="gw-arrow" aria-hidden="true">→</div>
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3l7 3v6c0 5-3.5 8-7 9-3.5-1-7-4-7-9V6z"/><path d="M9 12l2 2 4-4"/></svg><h3 class="gl-h3">Validate + normalize</h3><p>Schema-checked, de-duplicated and standardized across jurisdictions.</p></div>
<div class="gw-arrow" aria-hidden="true">→</div>
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 7h11l4 4v6H4z"/><circle cx="8.5" cy="14" r="1.4"/><path d="M12 5l1 2 2 1-2 1-1 2-1-2-2-1 2-1z"/></svg><h3 class="gl-h3">AI topic tagging</h3><p>A model reads each bill and labels it by topic — clearly marked as context.</p></div>
<div class="gw-arrow" aria-hidden="true">→</div>
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 5l-4 4 4 4M16 5l4 4-4 4"/><path d="M13 4l-2 16"/></svg><h3 class="gl-h3">Open data</h3><p>Plain JSON and open RSS feeds written straight into the site.</p></div>
<div class="gw-arrow" aria-hidden="true">→</div>
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 9h18M9 9v11"/></svg><h3 class="gl-h3">Your dashboards</h3><p>Legislation, Hearings and Know Your Ballot — what you actually use.</p></div>
</div>
<h3 class="gl-h3 gl-subh">How it stays trustworthy</h3>
<div class="gw-trust">
<div class="gw-trust-card"><b>Refreshed twice a day</b><span>Every pipeline re-runs on a schedule, so the pages track what government is actually doing.</span></div>
<div class="gw-trust-card"><b>Traceable to the source</b><span>Every record links back to the official government page it came from — nothing is invented.</span></div>
<div class="gw-trust-card"><b>Fail-soft by design</b><span>If a source goes down, the page keeps the last good data instead of breaking.</span></div>
<div class="gw-trust-card"><b>Open RSS feeds</b><span>Follow a bill, a topic, a state, a race or a hearing in any feed reader.</span></div>
<div class="gw-trust-card"><b>Fully open source</b><span>Every scraper, schema and page lives in one public repo you can read and run.</span></div>
<div class="gw-trust-card"><b>Honest about limits</b><span>AI tags and news-sourced names are labeled as context, never as the official record.</span></div>
</div>
<div class="gl-btns gl-more"><a class="gl-btn gl-btn-ghost" href="../dashboard/architecture.html">The full technical picture</a><a class="gl-btn gl-btn-ghost" href="https://github.com/chihacknight/govbot" target="_blank" rel="noopener">Read the code ↗</a></div>
</div>
</section>

<section id="why" class="gl-sec gl-band">
<div class="gl-wrap gl-narrow">
<h2 class="gl-h2">Why Govbot?</h2>
<p class="gl-quote">Why don't we pay attention to our representatives between elections?</p>
<p class="gl-p gl-long">Legislative data is hard to parse, track, and organize. Activists, concerned citizens, and the curious may not have the time, resources, or expertise to build out duplicative tech stacks. Existing solutions depend on the organizations and companies willing to keep running them. Google's <a href="https://developers.google.com/civic-information/" target="_blank" rel="noopener">Civic Information API</a> representatives lookup, for example, was shut down in 2025.</p>
<p class="gl-p gl-long">The Govbot team's goal is to bridge this gap by building the framework for federated, open-source, non-profit legislative data. Built as a <a href="https://chihacknight.org" target="_blank" rel="noopener">Chi Hack Night</a> <a href="https://github.com/chihacknight/breakout-groups/issues/219" target="_blank" rel="noopener">Breakout Group</a>, the project includes an open-source, simplified, and expanded version of <a href="https://open.pluralpolicy.com/data/" target="_blank" rel="noopener">Open States'</a> data on state and federal legislation, plus the example applications on the <a href="../made-with/">Made With Govbot</a> page.</p>
<div class="gl-btns"><a class="gl-btn gl-btn-ghost" href="https://youtu.be/IFnE1oeUIXo" target="_blank" rel="noopener">Project overview and demo (video) ↗</a></div>
</div>
</section>

<section id="history" class="gl-sec">
<div class="gl-wrap gl-narrow">
<h2 class="gl-h2">History</h2>
<p class="gl-sub">Govbot began in 2022 with a simple goal: a place for simplified, summarized updates on legislative action that you could follow or filter by topic. Each year has its own page.</p>
<ol class="gl-timeline">
<li><a href="../2022-Socratic-Center/index.html">2022 · Socratic Center</a><span>Find who represents you. Joined Chi Hack Night as a breakout group.</span></li>
<li><a href="../2023-Civi-Social/index.html">2023 · Civi Social</a><span>Chicago residents talk directly with their elected officials.</span></li>
<li><a href="../2024-Windy-Civi/index.html">2024 · Windy Civi</a><span>One app for local, state &amp; federal bills, with AI summaries.</span></li>
<li><a href="../2025_deck.html">2025 · Democratic infrastructure</a><span>No new app, no private APIs: open data anyone can run. Read last year's deck (<a href="../2025_deck.pdf">PDF</a>).</span></li>
<li class="is-now"><strong>2026 · Govbot today</strong><span>56 open datasets and the civic tools built on them.</span><span>October · <a href="../dashboard/illinois-elections-v1.html">Illinois Elections v1, the original ballot guide (archived)</a></span><span>November · <a href="../download/">Govbot Desktop: download the app and connect Claude</a></span></li>
<li class="is-next"><strong>Next · On the roadmap</strong><span>From our open GitHub issues — anyone can pick one up.</span><div class="gl-road"><a class="gl-road-item" href="https://github.com/chihacknight/govbot/issues/25" target="_blank" rel="noopener"><b>Govbot in more AI apps ↗</b><i>Claude works today. ChatGPT and other assistants are next.</i></a><a class="gl-road-item" href="https://github.com/chihacknight/govbot/issues/19" target="_blank" rel="noopener"><b>Easier installs ↗</b><i>Homebrew, npm, Docker and Windows.</i></a><a class="gl-road-item" href="https://github.com/chihacknight/govbot/issues/28" target="_blank" rel="noopener"><b>More of government ↗</b><i>Executive actions, Chicago City Council and full bill text.</i></a><a class="gl-road-item" href="https://github.com/chihacknight/govbot/issues/111" target="_blank" rel="noopener"><b>Fresher, fuller data ↗</b><i>Catch up lagging states and split repos by session.</i></a></div><a class="gl-road-cta" href="https://github.com/chihacknight/govbot/issues?q=is%3Aissue%20is%3Aopen%20label%3A%22good%20first%20issue%22" target="_blank" rel="noopener"><span class="gl-gh" aria-hidden="true"><svg viewBox="0 0 24 24" fill="currentColor"><path d="M12 .3a12 12 0 0 0-3.8 23.4c.6.1.8-.3.8-.6v-2.2c-3.3.7-4-1.4-4-1.4-.6-1.4-1.4-1.8-1.4-1.8-1-.7.1-.7.1-.7 1.2.1 1.8 1.2 1.8 1.2 1 1.8 2.8 1.3 3.5 1 0-.8.4-1.3.7-1.6-2.7-.3-5.5-1.3-5.5-6 0-1.2.5-2.3 1.3-3.1-.2-.4-.6-1.6 0-3.2 0 0 1-.3 3.4 1.2a11.5 11.5 0 0 1 6 0C17.3 4.6 18.3 5 18.3 5c.7 1.6.2 2.9.1 3.2.8.8 1.3 1.9 1.3 3.1 0 4.6-2.8 5.6-5.5 5.9.4.4.8 1.1.8 2.2v3.3c0 .3.2.7.8.6A12 12 0 0 0 12 .3"/></svg></span>Pick a good first issue ↗</a></li>
</ol>
</div>
</section>

<section id="contribute" class="gl-crew" aria-label="Built by the Govbot community">
<div class="gl-wrap gl-crew-space" id="gl-crew">
<div class="gl-crew-card gl-crew-term" aria-hidden="true"><div class="gl-crew-bar"><b style="background:#F87171"></b><b style="background:#FBBF24"></b><b style="background:#3FB37F"></b><span>govbot — terminal</span></div><div class="gl-crew-code"><div class="gl-crew-hist" id="gl-crew-hist"><span><i>$</i> govbot init</span><span><i>$</i> govbot clone wy il</span><span><i>$</i> govbot logs | govbot tag</span><span><i>$</i> govbot load --memory-limit 32GB</span><span><i>$</i> govbot build</span></div><span class="gl-crew-in"><i>$</i> <span class="gl-crew-typed" id="gl-crew-typed">duckdb --ui govbot_data/govbot.duckdb</span><b class="gl-crew-caret"></b></span></div></div>
<div class="gl-crew-card gl-crew-pr" aria-hidden="true"><div class="gl-crew-pr-top"><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="6" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M6 8.5v7M18 15.5V10a3 3 0 0 0-3-3h-4"/></svg>Pull request #192<span class="gl-crew-merged">Merged</span></div><div class="gl-crew-pr-t">Shared site header, logo → homepage, live Social bots feed</div></div>
<div class="gl-crew-card gl-crew-yml" aria-hidden="true"><div class="gl-crew-bar"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 3h9l4 4v14H6z"/><path d="M14 3v5h5"/></svg><span>govbot.yml</span></div><div class="gl-crew-yml-code"><span class="ln">1</span><span><em>repos</em>:</span><span class="ln">2</span><span>  - all</span><span class="ln">3</span><span><em>tags</em>:</span><span class="ln">4</span><span>  <em id="gl-crew-key">housing</em>:</span><span class="ln">5</span><span>    <em>description</em>: |</span><span class="ln">6</span><span>      <span id="gl-crew-d1">Housing affordability, rental</span></span><span class="ln">7</span><span>      <span id="gl-crew-d2">and tenant protections,</span></span><span class="ln">8</span><span>    <em>threshold</em>: <u>0.72</u></span></div></div>
<div class="gl-crew-card gl-crew-rss" aria-hidden="true"><span class="gl-crew-rss-ico"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 11a9 9 0 0 1 9 9"/><path d="M4 4a16 16 0 0 1 16 16"/><circle cx="5" cy="19" r="1"/></svg></span><span><span class="gl-crew-rss-t">hearings.xml</span><span class="gl-crew-rss-d">Refreshed twice a day</span></span></div>
<div class="gl-crew-copy" id="gl-crew-copy">
<p class="gl-crew-text">Govbot is built by people who believe government information should be open to everyone.</p>
<a class="gl-crew-btn" href="https://github.com/chihacknight/govbot/graphs/contributors?all=1" target="_blank" rel="noopener"><span class="gl-crew-faces"><img src="../dashboard/assets/contributors/sartaj.png" alt="" width="24" height="24" loading="lazy"><img src="../dashboard/assets/contributors/tamara-builds.png" alt="" width="24" height="24" loading="lazy"><img src="../dashboard/assets/contributors/frankies2727.png" alt="" width="24" height="24" loading="lazy"><img src="../dashboard/assets/contributors/GrossNate.png" alt="" width="24" height="24" loading="lazy"><img src="../dashboard/assets/contributors/kouglas.png" alt="" width="24" height="24" loading="lazy"></span>18 contributors · Meet them ↗</a>
</div>
<div class="gl-crew-fx" id="gl-crew-fx" aria-hidden="true"></div><div class="gl-crew-cursors" id="gl-crew-cursors" aria-hidden="true"></div>
</div>
</section>

<section class="gl-sec">
<div class="gl-wrap gl-narrow">
<h2 class="gl-h2">Contribute</h2>
<p class="gl-sub">The repo is a monorepo. Everything under <span class="gl-mono">actions/</span> is a self-contained module that runs as a plain script and as a GitHub Action.</p>
<div class="gw-trust">
<div class="gw-trust-card"><b>Pick up an issue</b><span>Good first issues are labeled and open to anyone. <a href="https://github.com/chihacknight/govbot/issues?q=is%3Aissue%20is%3Aopen%20label%3A%22good%20first%20issue%22" target="_blank" rel="noopener">Browse them ↗</a></span></div>
<div class="gw-trust-card"><b>Join Chi Hack Night</b><span>Say hello on the <a href="https://chihacknight.slack.com/archives/C047500M5RS" target="_blank" rel="noopener">Chi Hack Night Slack ↗</a>, or come to a <a href="https://chihacknight.org" target="_blank" rel="noopener">Tuesday meeting ↗</a>.</span></div>
<div class="gw-trust-card"><b>How an action is built</b><span>A basic script (Python, Bash, Rust or TypeScript) with args, an <span class="gl-mono">action.yml</span>, types defined in JSON Schema under <span class="gl-mono">schemas/</span>, and real outputs in <span class="gl-mono">__snapshots__/</span> as its tests.</span></div>
<div class="gw-trust-card"><b>Work on the CLI</b><span>You need <a href="https://rustup.rs/" target="_blank" rel="noopener">Rust &amp; Cargo ↗</a> and <span class="gl-mono">just</span>. In <span class="gl-mono">actions/govbot</span>: <span class="gl-mono">just setup</span>, <span class="gl-mono">just govbot ...</span>, <span class="gl-mono">just test</span>, <span class="gl-mono">just review</span>, <span class="gl-mono">just mocks wy il</span>.</span></div>
<div class="gw-trust-card"><b>Use your own data repos</b><span>Point govbot at them with <span class="gl-mono">GOVBOT_REPO_URL_TEMPLATE="https://gitsite.com/org/{locale}.git" govbot ...</span></span></div>
</div>
<div class="gl-btns gl-more"><a class="gl-btn gl-btn-ghost" href="https://github.com/chihacknight/govbot" target="_blank" rel="noopener">Contribute on GitHub ↗</a></div>
</div>
</section>

<section id="faq" class="gl-sec gl-band">
<div class="gl-wrap gl-narrow">
<h2 class="gl-h2">Questions</h2>
<div class="gl-faq">
<details open><summary>What is Govbot?</summary><p>Govbot is an open-source toolkit and dataset that turns U.S. legislative activity into git repositories anyone can clone, analyze and build on. Each jurisdiction's legislation is its own repository; you can stream it as JSON Lines through Unix pipes or load it into DuckDB and query every state at once with SQL.</p></details>
<details><summary>Who runs Govbot?</summary><p>Govbot is an open-source project of Chi Hack Night, built by its contributors. The code and the data repositories are public on GitHub.</p></details>
<details><summary>Which jurisdictions does Govbot cover?</summary><p>Fifty-six: all 50 states, the federal Congress, Washington, D.C., and four territories (Guam, Puerto Rico, the U.S. Virgin Islands and the Northern Mariana Islands).</p></details>
<details><summary>Is the data free to reuse?</summary><p>Yes. The bill data published for download on this site (the CSV files, data.json and the per-state JSON files) is licensed under Creative Commons Attribution 4.0 (CC BY 4.0). You may share and adapt it for any purpose, including commercially, as long as you credit "Govbot (Chi Hack Night)". The underlying records are public government records. The license covers the published data, not the source code.</p></details>
<details><summary>How current is the data?</summary><p>The site rebuilds twice a day. How recent a jurisdiction's bills are depends on its scraper, and some scrapers are paused while scraping moves to a new system, so the newest bills may be missing there. Every bill record carries its own dates, and each state's repository shows when it was last updated.</p></details>
<details><summary>How are bills tagged and summarized?</summary><p>New bills are tagged and scored on-device by a private sentence-transformer model (ONNX) with a keyword fallback. It is small enough to run for free on GitHub Actions, so no bill text leaves your pipeline and there is no per-token cost. AI topic tags are context, never the official record.</p></details>
<details><summary>Can I see the code?</summary><p>Yes. The toolkit and this site: <a href="https://github.com/chihacknight/govbot" target="_blank" rel="noopener">chihacknight/govbot ↗</a>. The data: one repo per legislative session at <a href="https://github.com/orgs/govbot-data/repositories" target="_blank" rel="noopener">govbot-data ↗</a> (from 2027), and one repo per jurisdiction with every earlier session at <a href="https://github.com/orgs/govbot-history/repositories" target="_blank" rel="noopener">govbot-history ↗</a>.</p></details>
<details><summary>How is the data structured?</summary><p>Each bill is a folder with its metadata, action logs and bill text. See the <a href="https://github.com/chihacknight/govbot/blob/main/actions/format/docs/DATA_STRUCTURES.md" target="_blank" rel="noopener">data structure ↗</a>.</p></details>
<details><summary>How do I get the data?</summary><p>No coding: open <a href="../dashboard/legislation.html#download">Explore Legislation, Download the data</a> for every bill as a spreadsheet (CSV, opens in Excel or Google Sheets), one state at a time or all at once. For full records, run <span class="gl-mono">govbot clone il</span> (or <span class="gl-mono">all</span>) from the <a href="../download/#cli">command line</a>, or <a href="https://github.com/orgs/govbot-data/repositories" target="_blank" rel="noopener">browse the repos ↗</a>. To add a new jurisdiction, use the <a href="https://github.com/chihacknight/govbot/blob/main/actions/format/docs/for-caller-repos/README_TEMPLATE.md" target="_blank" rel="noopener">scraper template ↗</a>; to run many pipelines, see the <a href="https://github.com/chihacknight/govbot/tree/main/actions/pipeline-manager" target="_blank" rel="noopener">pipeline manager ↗</a>.</p></details>
<details><summary>Can I use it from an AI assistant without installing anything?</summary><p>Yes. Give Claude or ChatGPT the <a href="https://chihacknight.github.io/govbot/llms.txt" target="_blank" rel="noopener">llms.txt ↗</a> guide and it can read the data straight from GitHub. The prompt to paste is on the <a href="../download/#ai">Download page</a>. It works best for specific questions; for cross-state number-crunching use the command line and DuckDB.</p></details>
<details><summary>How do I stay in touch?</summary><p>Join our channel on the <a href="https://chihacknight.slack.com/archives/C047500M5RS" target="_blank" rel="noopener">Chi Hack Night Slack ↗</a>, or follow us on <a href="https://bsky.app/profile/govboteducation.bsky.social" target="_blank" rel="noopener">Bluesky ↗</a>, <a href="https://x.com/govbot27" target="_blank" rel="noopener">X ↗</a> and <a href="https://www.instagram.com/legislationtracker.govbot/?hl=en" target="_blank" rel="noopener">Instagram ↗</a>.</p></details>
</div>
</div>
</section>

</div>
