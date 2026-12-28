import { options, type VNode } from "preact";

// `{text && <div>…</div>}` leaves an empty text when there is nothing to show. Preact would then take
// the element after it for the new one, and start that one afresh. Nothing at all keeps them apart.
const before = options.vnode;
options.vnode = (v: VNode) => {
  const inside = (v.props as { children?: unknown }).children;
  if (Array.isArray(inside)) for (let i = 0; i < inside.length; i++) if (inside[i] === "") inside[i] = null;
  before?.(v);
};
