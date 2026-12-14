// A small popover under a tab can run off the window's edge on a phone-wide window. This slides it
// back inside, by a few pixels at most the width of the overflow, once it is shown.
export function keepInView(node: HTMLElement, _shown?: unknown) {
  const fit = () => {
    node.style.translate = "";
    const r = node.getBoundingClientRect();
    if (!r.width) return;
    const room = document.documentElement.clientWidth;
    let dx = 0;
    if (r.right > room - 8) dx = room - 8 - r.right;
    if (r.left + dx < 8) dx = 8 - r.left;
    if (dx) node.style.translate = `${Math.round(dx)}px 0`;
  };
  requestAnimationFrame(fit);
  return {
    update() {
      requestAnimationFrame(fit);
    },
  };
}
