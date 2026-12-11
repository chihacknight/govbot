<div class="gb-landing" data-up="../">

<section class="gl-pagehead">
<div class="gl-wrap has-art">
<h1 class="gl-h1">How It <span class="gl-accent">Works</span></h1>
<p class="gl-lede">Govbot collects records from government sources, turns them into one clean open format, and publishes them as data anyone can use.</p>
<div class="gl-btns"><a class="gl-btn gl-btn-ghost" href="#stream">Overview</a><a class="gl-btn gl-btn-ghost" href="#pipeline">Step by step</a><a class="gl-btn gl-btn-ghost" href="#trust">Trustworthy</a></div>
<div class="gl-ph-art is-drawing"><picture><source srcset="../dashboard/assets/govbot/govbot-uncle-sam.webp" type="image/webp"><img src="../dashboard/assets/govbot/govbot-uncle-sam.png" width="276" height="374" alt="Govbot, a small hand-drawn robot waving, in a red, white and blue Uncle Sam top hat." decoding="async"></picture></div>
</div>
</section>

<section id="stream" class="gl-sec gl-finale">
<div class="gl-wrap">
<div class="gl-finale-head"><h2 class="gl-h2 gl-h2-lg">From the firehose to the point.</h2><p class="gl-finale-sub">Govbot is an open-source infrastructure and data system that turns U.S. government legislative activity into structured, version-controlled, AI-processable data that anyone can build on.</p></div>
<figure class="stream-figure">
<canvas id="stream-canvas" role="img" aria-label="Animation: a chaotic stream of raw government records (bills, hearings, votes, ballots, filings) flows in from the left into the Govbot robot, which sorts them into calm, labeled topic lanes on the right: AI and data centers, education, housing, labor rights, transportation, and more."></canvas>
<div class="stream-bot" aria-hidden="true"><img class="stream-bot-img" src="../dashboard/assets/govbot/govbot-body.webp" alt="" width="124" height="146" loading="lazy" decoding="async"><span class="stream-bot-name">Govbot</span></div>
<figcaption class="stream-cap"><span class="stream-cap-l">Raw government activity</span><span class="stream-cap-r">Understandable topics</span></figcaption>
</figure>
<div class="gl-btns gl-center"><a class="gl-btn gl-btn-ghost" href="../made-with/">Explore the projects</a><a class="gl-btn gl-btn-ghost" href="../about/#contribute">Contribute</a></div>
</div>
</section>

<section id="pipeline" class="gl-sec gl-band">
<div class="gl-wrap">
<div class="gl-sec-intro"><h2 class="gl-h2">Step by step</h2></div>
<div class="gw-pipeline" role="img" aria-label="Government sources, then Govbot pipelines, then validate and normalize, then AI topic tagging, then open data, then your dashboards">
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 9l9-5 9 5"/><path d="M4 9v10h16V9"/><path d="M8 19v-6M12 19v-6M16 19v-6"/></svg><h3 class="gl-h3">Government sources</h3><p>The official record from 50+ legislatures, agencies and election boards.</p></div>
<div class="gw-arrow" aria-hidden="true">→</div>
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="3.2"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.5 5.5l2 2M16.5 16.5l2 2M18.5 5.5l-2 2M7.5 16.5l-2 2"/></svg><h3 class="gl-h3">Govbot pipelines</h3><p>Automated scrapers pull the data twice a day on GitHub Actions.</p></div>
<div class="gw-arrow" aria-hidden="true">→</div>
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3l7 3v6c0 5-3.5 8-7 9-3.5-1-7-4-7-9V6z"/><path d="M9 12l2 2 4-4"/></svg><h3 class="gl-h3">Validate + normalize</h3><p>Schema-checked, de-duplicated and standardized across jurisdictions.</p></div>
<div class="gw-arrow" aria-hidden="true">→</div>
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 7h11l4 4v6H4z"/><circle cx="8.5" cy="14" r="1.4"/><path d="M12 5l1 2 2 1-2 1-1 2-1-2-2-1 2-1z"/></svg><h3 class="gl-h3">AI topic tagging</h3><p>A model reads each bill and labels it by topic, clearly marked as context.</p></div>
<div class="gw-arrow" aria-hidden="true">→</div>
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 5l-4 4 4 4M16 5l4 4-4 4"/><path d="M13 4l-2 16"/></svg><h3 class="gl-h3">Open data</h3><p>Plain JSON and open RSS feeds written straight into the site.</p></div>
<div class="gw-arrow" aria-hidden="true">→</div>
<div class="gw-stage"><svg class="gw-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 9h18M9 9v11"/></svg><h3 class="gl-h3">Your dashboards</h3><p>Legislation, Hearings, Know Your Ballot and whatever you build.</p></div>
</div>
<h3 id="trust" class="gl-h3 gl-subh">How it stays trustworthy</h3>
<div class="gw-trust">
<div class="gw-trust-card"><b>Refreshed twice a day</b><span>Every pipeline re-runs on a schedule, so the pages track what government is actually doing.</span></div>
<div class="gw-trust-card"><b>Traceable to the source</b><span>Every record links back to the official government page it came from. Nothing is invented.</span></div>
<div class="gw-trust-card"><b>Fail-soft by design</b><span>If a source goes down, the page keeps the last good data instead of breaking.</span></div>
<div class="gw-trust-card"><b>Open RSS feeds</b><span>Follow a bill, a topic, a state, a race or a hearing in any feed reader.</span></div>
<div class="gw-trust-card"><b>Fully open source</b><span>Every scraper, schema and page lives in one public repo you can read and run.</span></div>
<div class="gw-trust-card"><b>Honest about limits</b><span>AI tags and news-sourced names are labeled as context, never as the official record.</span></div>
</div>
<div class="gl-btns gl-more"><a class="gl-btn gl-btn-ghost" href="../dashboard/architecture.html">The full technical picture</a><a class="gl-btn gl-btn-ghost" href="https://github.com/chihacknight/govbot" target="_blank" rel="noopener">Read the code ↗</a></div>
</div>
</section>

</div>
