import {
  Activity,
  Boxes,
  Building2,
  Code2,
  Database,
  FileKey,
  Fingerprint,
  Home,
  KeyRound,
  Landmark,
  Link2,
  type LucideIcon,
  ScrollText,
  ShieldQuestion,
  Wrench,
} from "lucide-react";

export type NavItem = { title: string; href: string; icon: LucideIcon };
export type NavSection = { title?: string; items: NavItem[] };

export const navSections: NavSection[] = [
  {
    items: [
      { title: "Dashboard", href: "/dashboard", icon: Home },
      { title: "Tenants", href: "/tenants", icon: Building2 },
    ],
  },
  {
    title: "Data",
    items: [
      { title: "App data", href: "/data", icon: Boxes },
      { title: "Database", href: "/database", icon: Database },
    ],
  },
  {
    title: "Identity & access",
    items: [
      { title: "Entities", href: "/entities", icon: Fingerprint },
      { title: "Access", href: "/access", icon: ShieldQuestion },
      { title: "Audit", href: "/audit", icon: ScrollText },
    ],
  },
  {
    title: "Operations",
    items: [
      { title: "System health", href: "/operations/health", icon: Activity },
      {
        title: "Signing keys",
        href: "/operations/signing-keys",
        icon: KeyRound,
      },
    ],
  },
  {
    title: "PKI",
    items: [
      { title: "Authorities", href: "/pki/authorities", icon: Landmark },
      { title: "Certificates", href: "/pki/certificates", icon: FileKey },
      { title: "Actions", href: "/pki/actions", icon: Wrench },
    ],
  },
  {
    title: "Developer",
    items: [
      { title: "Endpoints", href: "/endpoints", icon: Link2 },
      { title: "Playground", href: "/playground", icon: Code2 },
    ],
  },
];

export function isAt(pathname: string, href: string) {
  return pathname === href || pathname.startsWith(`${href}/`);
}

/** The section of the page at `href`. */
export function sectionOf(href: string) {
  return navSections.find((s) => s.items.some((i) => isAt(href, i.href)))
    ?.title;
}

/** What to call the page at `pathname`, and the page it is under, if any. */
export function placeOf(pathname: string) {
  const items = navSections.flatMap((section) => section.items);
  const item = items.find((i) => isAt(pathname, i.href));
  if (item) return { item, below: pathname !== item.href };
  return pathname === "/profile" ? { title: "Profile" } : {};
}
