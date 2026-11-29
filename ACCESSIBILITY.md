# Accessibility

Govbot turns U.S. legislative activity into open data and pages anyone can use. "Anyone" includes people who use a screen reader, a keyboard, zoom, voice control or reduced motion, and people on an old phone or a slow connection. This statement covers the Govbot site (the homepage, Explore Legislation, Search, How Govbot Works, Govbot for Claude and the docs) and the data downloads.

## Our goal

We aim to meet [WCAG 2.2](https://www.w3.org/TR/WCAG22/) Level AA. That is a target, not a claim: no formal accessibility audit has been done, so we don't say the site conforms.

## What the site does today

- **Keyboard:** every page's first stop is a "Skip to content" link past the header and its menus. The menus open and close with the keyboard, and Escape closes them.
- **No dimmed text:** body and secondary text use the full-contrast text colour in both light and dark themes, and links use a colour chosen for contrast (about 9:1 dark, 7:1 light).
- **Maps have a list:** Explore Legislation's map of the states has a "List view" with every jurisdiction as a card.
- **Motion:** the animations stop when they're off screen or the tab is hidden. They show one still picture when your device asks for reduced motion. The homepage's scrolling feed of posts pauses while you hover over it or focus inside it.
- **Data in plain formats:** the bill data downloads as CSV (spreadsheets) and JSON, usable with whatever tools you prefer.
- **Phones:** every page is built to work at phone width without sideways scrolling.

## Supported environments

| What | How we check it |
|---|---|
| Chrome and Edge (Chromium), on phone and desktop screen sizes | Automated browser checks on changes, in both themes |
| Reduced motion | Checked when an animation changes |
| Firefox and Safari | Expected to work; not tested on every change |
| Screen readers (VoiceOver, NVDA, TalkBack, JAWS) | **Not yet tested regularly.** Reports from screen-reader users are especially welcome. |

## Known limitations

- **Two homepage animations loop with no pause button:** the "Built together" contributors' cursors and the "From the firehose to the point" finale. They stop when you scroll past them. Turning on your device's reduced-motion setting stops them.
- **The maps are visual.** On Explore Legislation, use "List view" instead. Pages built on Govbot with maps of their own say how to work around them in their own statements.
- **Government documents aren't ours.** Bills, summaries and PDFs from legislatures belong to them, and some aren't accessible. Where we can, we show a plain-language summary on the page with a link to its source.

## Report a barrier

If something on the site gets in your way, please tell us. You don't need to tell us anything about yourself or your disability, and you don't need to send a screenshot.

- **Email:** [chn.govbot@gmail.com](mailto:chn.govbot@gmail.com)
- **GitHub:** open an issue with the [Accessibility barrier](https://github.com/chihacknight/govbot/issues/new?template=accessibility.md) template.

It helps to say which page you were on and what you were trying to do.

## How we respond

- We aim to reply within a week.
- Each report becomes an issue labelled `accessibility`, so the work can be followed in public. Anything identifying you stays out of it.
- Barriers that stop someone finding or reading a bill, or downloading the data, come first.
- We tell you when it's fixed, or why it can't be fixed yet and what to do meanwhile.

## For contributors, people and coding agents alike

Before calling a change done, check that it:

- works with the keyboard alone, with a visible focus outline;
- gives every control and image a name a screen reader can read;
- keeps text at 4.5:1 contrast or better in both themes, and never shows information by colour alone;
- respects reduced motion, and gives anything that moves for more than five seconds a way to pause it;
- works at phone width without sideways scrolling.

These are part of question 3, "What regressions could it introduce?", in [CLAUDE.md](CLAUDE.md).

## Who keeps this current

The Govbot maintainers at Chi Hack Night. We review this statement when a page is added or redesigned, and at least once a year.

Last reviewed: November 29, 2026.

Suggestions for this statement are welcome at the same email address.
