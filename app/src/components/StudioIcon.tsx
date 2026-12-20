import type { ReactNode } from "react";

const paths = {
  render: <><rect x="3.5" y="6" width="17" height="14" rx="2.5"/><path d="M7 3.5h11"/>
    <path data-icon-facet="" d="M10 10v6l5-3-5-3Z"/><path d="M6.5 17h.5m10 0h.5"/></>,
  queue: <><rect x="3.5" y="4" width="17" height="7.5" rx="2.5"/>
    <path data-icon-facet="" d="M7.5 6.5h1.7L10.5 8 9.2 9.5H7.5L6 8l1.5-1.5Z"/>
    <path d="M13.5 8h3.5M5 15.5h14m-14 4h10"/></>,
  components: <><path data-icon-facet="" d="m12 3.5 7.5 4.2L12 12 4.5 7.7 12 3.5Z"/>
    <path d="m4.5 12 7.5 4.2 7.5-4.2m-15 4.3 7.5 4.2 7.5-4.2"/></>,
  settings: <><path d="M4 7h4m5 0h7M4 17h9m5 0h2"/>
    <rect data-icon-facet="" x="8" y="4.5" width="5" height="5" rx="1.5"/>
    <rect x="13" y="14.5" width="5" height="5" rx="1.5"/></>,
  guide: <><path data-icon-facet="" d="M12 6.4a6 6 0 0 0-4-1.9H4v13.8h4a5 5 0 0 1 4 1.7V6.4Z"/>
    <path d="M12 6.4a6 6 0 0 1 4-1.9h4v13.8h-4a5 5 0 0 0-4 1.7M7 8.5h2m6 0h2m-10 4h2m6 0h2"/></>,
  interpolation: <><path d="M6 5H5a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h1m12-14h1a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-1"/>
    <path data-icon-facet="" d="m12 7 5 5-5 5-5-5 5-5Z"/></>,
  gpu: <><rect x="3" y="5" width="18" height="13" rx="2"/><circle cx="10" cy="11.5" r="3"/><path d="M3 21v-3m4 0v2h7v-2m3-8h1m-1 4h1"/></>,
  phone: <><rect x="6" y="2.5" width="12" height="19" rx="3"/><path d="M10 5h4m-3 13.5h2"/></>,
  tune: <><path d="M4 6h16M4 12h16M4 18h16"/><path d="M8 3.5v5m8 1v5m-6 1v5"/></>,
  chevron: <path d="m9 6 6 6-6 6"/>,
  x: <path d="m6 6 12 12M18 6 6 18"/>,
  folder: <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/>,
  sequence: <><rect x="5" y="4" width="15" height="13" rx="2"/><path d="m6 14 4-4 3 3 2-2 4 4M3 8v11a2 2 0 0 0 2 2h12"/></>,
} satisfies Record<string, ReactNode>;

export function StudioIcon({ name, className }: { name: keyof typeof paths; className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor"
      strokeWidth="1.55" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      {paths[name]}
    </svg>
  );
}
