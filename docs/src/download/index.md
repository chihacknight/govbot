<div class="gb-landing" data-up="../">

<section class="gl-pagehead">
<div class="gl-wrap">
<h1 class="gl-h1">Download <span class="gl-accent">Govbot</span></h1>
<p class="gl-lede">Use the app, run the command line, or build your own project on the data. Everything here is free and open source.</p>
<div class="gl-btns"><a class="gl-btn gl-btn-ghost" href="#desktop">Govbot Desktop</a><a class="gl-btn gl-btn-ghost" href="#cli">Command line</a><a class="gl-btn gl-btn-ghost" href="#ai">Ask an AI</a><a class="gl-btn gl-btn-ghost" href="#build">Build your own</a></div>
</div>
</section>

<section id="desktop" class="gl-sec gl-dl">
<div class="gl-wrap">
<div class="cl-hero">
<div>
<div class="cl-app"><div><h2 class="cl-app-name">Govbot Desktop</h2><div class="cl-app-by">For Macs with Apple Silicon (M1 or newer) and Linux · by Chi Hack Night</div></div></div>
<p class="cl-tag">Download legislation to your computer, then ask Claude about bills, votes and legislators. Answers come from your own data and cite the official record.</p>
<a class="cl-dl" id="cl-dl" href="https://github.com/chihacknight/govbot/releases/latest/download/Govbot-mac-arm64.dmg"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 4v11M7 10l5 5 5-5M5 20h14"/></svg><span id="cl-dl-t">Download for Mac<small id="cl-dl-s">Apple Silicon · .dmg</small></span></a>
<div class="cl-meta">Other downloads: <a href="https://github.com/chihacknight/govbot/releases/latest/download/Govbot-mac-arm64.dmg">Mac (Apple Silicon)</a> · <a href="https://github.com/chihacknight/govbot/releases/latest/download/Govbot-linux-x64.AppImage">Linux (.AppImage)</a> · <a href="https://github.com/chihacknight/govbot/releases/latest/download/Govbot-linux-x64.deb">Linux (.deb)</a><br>Free and open source · <a href="https://github.com/chihacknight/govbot/releases?q=desktop" target="_blank" rel="noopener">All releases ↗</a> · <a href="https://github.com/chihacknight/govbot/tree/main/apps/desktop" target="_blank" rel="noopener">Source ↗</a></div>
<p class="cl-open"><b>Opening it the first time.</b> Early builds may be unsigned. <span id="cl-tip"></span></p>
</div>
<figure class="cl-mac">
<img class="cl-mac-light" src="../dashboard/assets/desktop/app-mac-light.webp" width="1488" height="1152" decoding="async" alt="Govbot Desktop on a Mac: the Data section with Illinois and Wyoming downloaded and Download buttons for California and D.C.">
<img class="cl-mac-dark" src="../dashboard/assets/desktop/app-mac-dark.webp" width="1488" height="1152" decoding="async" alt="Govbot Desktop on a Mac in the dark theme: the Data section with Illinois and Wyoming downloaded and Download buttons for California and D.C.">
</figure>
</div>
<h3 class="cl-h2">Before you start</h3>
<div class="cl-need">
<div><b>Nothing else to install</b><span>No Node, no terminal. Govbot Desktop carries everything it needs.</span></div>
<div><b>Your data stays with you</b><span>Bills and votes are saved in a <span class="gl-mono">govbot-workspace</span> folder in your home folder. No account, no API key, nothing about you is sent anywhere.</span></div>
<div><b>Claude</b><span>To ask questions you need Claude Code or Claude Desktop. <a href="https://claude.ai/download" target="_blank" rel="noopener">Get Claude ↗</a></span></div>
</div>
<h3 class="cl-h2" id="steps">How it works</h3>
<p class="cl-sub">The app is one screen with three sections.</p>
<ol class="cl-steps">
<li class="cl-step"><div><h4 class="cl-h4">Data</h4><p>Pick a state and click <b>Download</b> to get its current session. Earlier sessions are under <b>Other versions</b>, and the app asks before it downloads them.</p></div></li>
<li class="cl-step"><div><h4 class="cl-h4">Connect Claude</h4><p>One click connects govbot to Claude Code and to Claude Desktop. Then ask Claude about bills, votes and legislators. Answers come from the data on your own computer, with a citation for every claim. Restart Claude Desktop after you connect it.</p><figure class="cl-shot"><img src="../dashboard/assets/claude/cited-answer.webp" srcset="../dashboard/assets/claude/cited-answer-700.webp 700w, ../dashboard/assets/claude/cited-answer.webp 1400w" sizes="(min-width: 800px) 760px, 92vw" loading="lazy" width="1400" height="1179" decoding="async" alt="Claude answering “Find one Illinois bill about rent or tenants”. It used Govbot, names HB5528, and lists the repository, commit, file path and a link to the official ILGA bill status page."><figcaption>Every answer says where it came from, down to the file and the official page.</figcaption></figure></div></li>
<li class="cl-step"><div><h4 class="cl-h4">Contribute your computer <span class="cl-soon">Coming soon</span></h4><p>Lend your home connection to scrapers that cloud servers can't reach.</p></div></li>
</ol>
<h3 class="cl-h2">Things to ask</h3>
<p class="cl-sub">Starting with “Use Govbot” makes sure Claude looks in your data instead of searching the web. Click one to copy it.</p>
<div class="cl-try">
<button class="cl-chip" type="button">Use Govbot: who are my state legislators in Illinois, and what have they sponsored this session?<em>Copy</em></button>
<button class="cl-chip" type="button">Use Govbot: find Illinois bills about rent or tenants, and show me where each one came from.<em>Copy</em></button>
<button class="cl-chip" type="button">Use Govbot: how did Senator Bill Cunningham vote on the floor this session?<em>Copy</em></button>
<button class="cl-chip" type="button">Use Govbot: I care about public transit. Save that as a topic and tell me which Illinois bills match.<em>Copy</em></button>
<button class="cl-chip" type="button">Use Govbot: download Wyoming and show me the newest bills.<em>Copy</em></button>
<button class="cl-chip" type="button">Use Govbot: is Govbot up to date?<em>Copy</em></button>
</div>
<h3 class="cl-h2">Help</h3>
<div class="cl-faq">
<details open><summary>Will it open on my computer?</summary><p>Early builds may be unsigned, so your computer may warn you the first time.</p><ul><li><b>Mac:</b> open Govbot once and click <b>Done</b> on the warning. Then go to <b>System Settings → Privacy &amp; Security</b>, click <b>Open Anyway</b> next to Govbot, and confirm.</li><li><b>Linux (.AppImage):</b> run <span class="gl-mono">chmod +x Govbot-linux-x64.AppImage</span>, then run the file.</li></ul></details>
<details><summary>Already use Claude Code? Prefer the terminal?</summary><p>You can skip the app. The <a href="#cli">command line</a> below has the install and every command, and the <a href="https://github.com/chihacknight/govbot#readme" target="_blank" rel="noopener">README ↗</a> has the setup for Claude.</p></details>
<details><summary>Claude searched the web instead of using Govbot</summary><p>Start your question with “Use Govbot”. Open Govbot Desktop and check that Claude shows as connected. For Claude Desktop, restart it after you connect.</p></details>
<details><summary>Where is my data, and what leaves my computer?</summary><p>Everything is in <span class="gl-mono">govbot-workspace</span> in your home folder: the public legislation you downloaded and a <span class="gl-mono">govbot.yml</span> file with the topics you care about, which you can open and edit. Govbot downloads public data from GitHub. It never asks for your address and never sends what you look up anywhere. Claude itself still sees your conversation, as with any chat.</p></details>
<details><summary>Which states are covered?</summary><p>All 50 states, Washington D.C., U.S. Congress and the territories. Coverage varies. For example, Massachusetts publishes no roll-call votes, and Govbot tells you when something isn't in the data instead of guessing.</p></details>
<details><summary>Can I ask from my phone, with nothing installed?</summary><p>Yes. Give any AI assistant the <a href="../llms.txt">llms.txt</a> guide and it can read the data straight from GitHub. See <a href="#ai">Ask an AI</a>.</p></details>
</div>
</div>
</section>

<section id="cli" class="gl-sec gl-band">
<div class="gl-wrap">
<div class="gl-sec-intro"><h2 class="gl-h2">Command line</h2><p class="gl-sub">Each jurisdiction is a git repo. Clone it, stream it as JSON Lines, tag it with private local models, or load it into DuckDB and query every state at once.</p></div>
<div class="gl-build">
<div class="gl-cli-main">
<h3 class="gl-h3">Install</h3>
<div class="gl-code"><span class="gl-code-t">sh -c "$(curl -fsSL https://raw.githubusercontent.com/chihacknight/govbot/main/actions/govbot/scripts/install-nightly.sh)"</span><button type="button" class="gl-copy" aria-label="Copy install command">Copy</button></div>
<h3 class="gl-h3">Basic commands</h3>
<ul class="gl-cmds">
<li><span class="gl-mono">govbot</span><span>With no config file, a short wizard picks your jurisdictions and topics and sets up a GitHub Actions workflow. With a <span class="gl-mono">govbot.yml</span>, it runs the whole pipeline: clone, tag, build RSS.</span></li>
<li><span class="gl-mono">govbot clone all</span><span>Download every jurisdiction's legislation. Name some instead: <span class="gl-mono">govbot clone il ca ny</span>.</span></li>
<li><span class="gl-mono">govbot clone il:current</span><span>Only the current session's repo: small and kept up to date. <span class="gl-mono">il:archive</span> fetches the large archive of earlier sessions.</span></li>
<li><span class="gl-mono">govbot logs</span><span>Stream legislative activity as JSON Lines, one action per line.</span></li>
<li><span class="gl-mono">govbot logs | govbot tag</span><span>Tag bills by topic with a private, local model. No API keys, no per-token cost.</span></li>
<li><span class="gl-mono">govbot load</span><span>Load every bill's metadata into DuckDB for SQL. Needs the <a href="https://duckdb.org/docs/installation/" target="_blank" rel="noopener">DuckDB CLI ↗</a>.</span></li>
<li><span class="gl-mono">govbot build</span><span>Generate RSS feeds for your topics.</span></li>
<li><span class="gl-mono">govbot delete all</span><span>Remove all downloaded data.</span></li>
<li><span class="gl-mono">govbot update</span><span>Update govbot to the latest version.</span></li>
<li><span class="gl-mono">govbot --help</span><span>See every command and option.</span></li>
</ul>
</div>
<div class="gl-build-side">
<div class="gl-card">
<span class="gl-card-t" style="color: var(--gb-link)">Query with SQL (DuckDB)</span>
<p class="gl-p">Data lives under <span class="gl-mono">./govbot_data/</span> in the folder you run govbot from, or <span class="gl-mono">$GOVBOT_DIR</span>.</p>
<div class="gl-code"><span class="gl-code-t">govbot load<br>govbot load --memory-limit 32GB --threads 8<br>duckdb --ui govbot_data/govbot.duckdb</span><button type="button" class="gl-copy" aria-label="Copy DuckDB commands">Copy</button></div>
<div class="gl-code"><span class="gl-code-t">SELECT *<br>FROM read_json_auto(<br>  'govbot_data/repos/**/bills/*/metadata.json')<br>LIMIT 10;</span><button type="button" class="gl-copy" aria-label="Copy SQL query">Copy</button></div>
</div>
<div class="gl-card">
<span class="gl-card-t" style="color: var(--gb-link)">Where the data lives</span>
<p class="gl-p">One repo per legislative session at <a href="https://github.com/orgs/govbot-data/repositories" target="_blank" rel="noopener">govbot-data ↗</a> (from 2027), and one repo per jurisdiction with every earlier session at <a href="https://github.com/orgs/govbot-history/repositories" target="_blank" rel="noopener">govbot-history ↗</a>. Each bill is a folder with its metadata, action logs and bill text.</p>
<div class="gl-btns"><a class="gl-btn gl-btn-ghost" href="https://github.com/chihacknight/govbot/blob/main/actions/format/docs/DATA_STRUCTURES.md" target="_blank" rel="noopener">Data structure ↗</a><a class="gl-btn gl-btn-ghost" href="https://github.com/chihacknight/govbot/blob/main/actions/govbot/DUCKDB.md" target="_blank" rel="noopener">DuckDB guide ↗</a></div>
</div>
</div>
</div>
</div>
</section>

<section id="build" class="gl-sec">
<div class="gl-wrap">
<div class="gl-sec-intro"><h2 class="gl-h2">Build your own</h2><p class="gl-sub">Each jurisdiction is a git repo. Tag bills with private, local models and query everything with SQL.</p></div>
<div class="gl-build">
<ol class="gl-steps">
<li class="gl-step"><span class="gl-step-n">1</span><div class="gl-step-b"><span class="gl-step-t">Install</span><p class="gl-p">Use the one-line installer under <a href="#cli">Command line</a>.</p></div></li>
<li class="gl-step"><span class="gl-step-n">2</span><div class="gl-step-b"><span class="gl-step-t">Run <span class="gl-mono">govbot</span></span><p class="gl-p">A short wizard picks your jurisdictions and topics, then sets up a GitHub Actions workflow.</p></div></li>
<li class="gl-step"><span class="gl-step-n">3</span><div class="gl-step-b"><span class="gl-step-t">Run it again — or grab one state</span><p class="gl-p">Clones the data, tags bills, publishes RSS. Just want the data?</p><div class="gl-code"><span class="gl-code-t">govbot clone il<br>govbot load</span><button type="button" class="gl-copy" aria-label="Copy clone commands">Copy</button></div></div></li>
</ol>
<div class="gl-build-side">
<div id="ai" class="gl-card">
<span class="gl-card-t" style="color: var(--gb-link)">No install? Ask an AI.</span>
<p class="gl-p">Paste this into Claude or ChatGPT, even on your phone. <a href="https://chihacknight.github.io/govbot/llms.txt" target="_blank" rel="noopener">llms.txt ↗</a> is the guide it reads, and <a href="https://chihacknight.github.io/govbot/catalog.json" target="_blank" rel="noopener">catalog.json ↗</a> lists every jurisdiction repo. This works best for specific questions; for big cross-state number-crunching, use the command line and DuckDB.</p>
<div class="gl-prompt"><span class="gl-code-t">Read this guide, then follow it to answer my question:<br>https://raw.githubusercontent.com/chihacknight/govbot/main/llms.txt<br><br>Question: What's the status of Wyoming HB0001 in the 2025 session, who sponsored it, and what's the official source link?</span><button type="button" class="gl-copy" aria-label="Copy AI prompt">Copy</button></div>
</div>
<div class="gl-btns"><a class="gl-btn gl-btn-ghost" href="https://github.com/chihacknight/govbot/blob/main/catalog.json" target="_blank" rel="noopener">Data catalog ↗</a><a class="gl-btn gl-btn-ghost" href="https://github.com/chihacknight/govbot/blob/main/actions/format/docs/DATA_STRUCTURES.md" target="_blank" rel="noopener">Data structure ↗</a><a class="gl-btn gl-btn-ghost" href="#cli">All commands &amp; SQL</a><a class="gl-btn gl-btn-ghost" href="https://github.com/chihacknight/govbot" target="_blank" rel="noopener">GitHub Repo ↗</a></div>
</div>
</div>
</div>
</section>

</div>
