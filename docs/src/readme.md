<div class="gb-landing">

<section id="desktop" class="gl-sec gl-dl gl-home-hero">
<div class="gl-wrap">
<div class="cl-hero">
<div>
<div class="cl-app"><div><h1 class="cl-app-name">Audit Your Politicians</h1><div class="cl-app-by">By volunteers at ChiHackNight</div></div></div>
<p class="cl-tag">See how the people who represent you voted on the issues you care about. Every answer cites the official record.</p>
<ol class="gl-paths">
<li><b>In Govbot Desktop.</b> Download the app, open <b>My Politicians</b>, and pick your state and districts.</li>
<li><b>In Claude.</b> With the Govbot connector installed, say <q>Audit my politicians</q>.</li>
</ol>
<a class="cl-dl" href="download/"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 4v11M7 10l5 5 5-5M5 20h14"/></svg><span>Download / Get Started</span></a>
<p class="gl-home-privacy">In Desktop, your districts stay on your computer, and an address is looked up only if you ask. In Claude, what you type goes to your chat.</p>
</div>
<figure class="cl-mac">
<img class="cl-mac-light" src="dashboard/assets/desktop/app-mp-light.webp" width="1488" height="1152" decoding="async" alt="Govbot Desktop on a Mac, on the My Politicians tab: Illinois House 12 and Senate 6 with housing, schools, transit and immigration, and cards for Margaret Croke and Sara Feigenholtz listing the bills each sponsored and how they voted.">
<img class="cl-mac-dark" src="dashboard/assets/desktop/app-mp-dark.webp" width="1488" height="1152" decoding="async" alt="Govbot Desktop on a Mac in the dark theme, on the My Politicians tab: Illinois House 12 and Senate 6 with housing, schools, transit and immigration, and cards for Margaret Croke and Sara Feigenholtz listing the bills each sponsored and how they voted.">
</figure>
</div>
</div>
</section>

<section class="gl-proof" aria-label="About Govbot in brief">
<div class="gl-wrap gl-proof-grid">
<div class="gl-proof-cell"><span class="gl-num is-word">56 Jurisdictions</span><span class="gl-num-label">Every state, Congress, DC and the territories.</span></div>
<div class="gl-proof-cell"><span class="gl-num is-word">Decentralized</span><span class="gl-num-label">Government data belongs to the people.</span></div>
<div class="gl-proof-cell"><span class="gl-num is-word">Built by humans</span><span class="gl-num-label">Volunteer-led at ChiHackNight for four years.</span></div>
<div class="gl-proof-cell"><span class="gl-num is-word">Ethical AI</span><span class="gl-num-label">Energy-efficient and fully local. It runs even on a Raspberry Pi.</span></div>
</div>
</section>

<section id="possibilities" class="gl-sec">
<div class="gl-wrap">
<div class="gl-sec-intro"><h2 class="gl-h2">Possibilities with Govbot</h2></div>
<div class="gl-pgrid gl-poss">
<div class="gl-pcard">
<h3 class="gl-h3">Audit your politicians</h3>
<p class="gl-p">Ask Claude to audit your politicians. With Govbot Desktop connected, it can build a dashboard of your elected officials' voting records and compare them with your own values.</p>
<div class="gl-prompt"><span class="gl-code-t">Audit my politicians. I care about public transit and housing.</span><button type="button" class="gl-copy" aria-label="Copy audit prompt">Copy</button></div>
<div class="gl-btns"><a class="gl-btn gl-btn-ghost" href="download/">Get Govbot Desktop</a></div>
</div>
<div class="gl-pcard">
<h3 class="gl-h3">Track the issues you care about</h3>
<p class="gl-p">For activists and organizers: follow bills by topic and get an update every time one moves. Our social media trackers do this for 13 topics, posting each new bill on Bluesky, Threads, Instagram and X.</p>
<div class="gl-btns"><a class="gl-btn gl-btn-ghost" href="made-with/">See the trackers</a><a class="gl-btn gl-btn-ghost" href="https://bsky.app/profile/govboteducation.bsky.social" target="_blank" rel="noopener">Follow on Bluesky ↗</a></div>
</div>
<div class="gl-pcard">
<h3 class="gl-h3">Build civic websites</h3>
<p class="gl-p">Govbot's open data runs sites like <a href="https://frankies2727.github.io/govbot-explore-bills/" target="_blank" rel="noopener">Explore Legislation ↗</a>, <a href="https://govbot-public-hearings.vercel.app/" target="_blank" rel="noopener">Govbot Public Hearings ↗</a> and <a href="https://govbot-know-your-ballot.vercel.app/" target="_blank" rel="noopener">Know Your Ballot ↗</a>. Build the next one.</p>
<div class="gl-btns"><a class="gl-btn gl-btn-ghost" href="made-with/">See what's been made</a><a class="gl-btn gl-btn-ghost" href="download/#build">Build your own</a></div>
</div>
</div>
</div>
</section>

</div>

<script type="application/ld+json">
{"@context":"https://schema.org","@graph":[
{"@type":"WebSite","@id":"https://getgovbot.org/#website","name":"Govbot","url":"https://getgovbot.org/","description":"Open legislative data for every U.S. legislature: clone it, query it, build on it.","publisher":{"@id":"https://chihacknight.org/#org"},"inLanguage":"en"},
{"@type":"Organization","@id":"https://chihacknight.org/#org","name":"ChiHackNight","url":"https://chihacknight.org/"},
{"@type":"SoftwareSourceCode","name":"govbot","description":"A terminal-native toolkit that turns government updates into git repositories you can analyze, query and build on.","codeRepository":"https://github.com/chihacknight/govbot","url":"https://getgovbot.org/","author":{"@id":"https://chihacknight.org/#org"}},
{"@type":"Dataset","name":"Govbot legislation data","description":"Bills, actions, sponsors and topics for 56 U.S. jurisdictions (50 states, the federal Congress, Washington, D.C. and four territories), published as CSV and JSON downloads and as one git repository per jurisdiction.","url":"https://getgovbot.org/download/#data","license":"https://creativecommons.org/licenses/by/4.0/","isAccessibleForFree":true,"creator":{"@id":"https://chihacknight.org/#org"},"citation":"Govbot (ChiHackNight), https://getgovbot.org/","keywords":["legislation","bills","legislatures","open data","government data","civic tech"],"distribution":[{"@type":"DataDownload","encodingFormat":"application/zip","contentUrl":"https://getgovbot.org/dashboard/downloads/govbot-bills-all.csv.zip"},{"@type":"DataDownload","encodingFormat":"application/json","contentUrl":"https://getgovbot.org/dashboard/data.json"},{"@type":"DataDownload","encodingFormat":"application/json","contentUrl":"https://getgovbot.org/dashboard/downloads/manifest.json"}]}
]}
</script>
