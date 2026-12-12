import type { Directive } from 'vue';

function revealCurrentFolder(el: HTMLElement) {
  el.scrollLeft = el.scrollWidth;
}

export const vFollowPath: Directive<HTMLElement> = {
  mounted: revealCurrentFolder,
  updated(el, { value, oldValue }) {
    if (value !== oldValue) revealCurrentFolder(el);
  },
};
