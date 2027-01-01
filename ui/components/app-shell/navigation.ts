import {
  Activity,
  Boxes,
  Building2,
  CalendarClock,
  Code2,
  Database,
  FileKey,
  Fingerprint,
  Home,
  KeyRound,
  Landmark,
  type LucideIcon,
  Plug,
  ScrollText,
  ShieldQuestion,
  Wrench,
} from "lucide-react";

export type NavItem = { title: string; href: string; icon: LucideIcon };

/** The app's own matters: what someone comes for. */
export const NAV: NavItem[] = [
  { title: "Home", href: "/home", icon: Home },
  { title: "Data", href: "/data", icon: Boxes },
  { title: "People", href: "/entities", icon: Fingerprint },
  { title: "Access", href: "/access", icon: ShieldQuestion },
  { title: "Audit", href: "/audit", icon: ScrollText },
  { title: "Tenants", href: "/tenants", icon: Building2 },
];

/** The platform under it, and tools for developers: closed until asked for. */
export const ADVANCED: NavItem[] = [
  { title: "Database", href: "/database", icon: Database },
  { title: "Playground", href: "/playground", icon: Code2 },
  { title: "Jobs", href: "/operations/jobs", icon: CalendarClock },
  { title: "System health", href: "/operations/health", icon: Activity },
  { title: "Signing keys", href: "/operations/signing-keys", icon: KeyRound },
  { title: "Sign-in apps", href: "/operations/apps", icon: Plug },
  { title: "Authorities", href: "/pki/authorities", icon: Landmark },
  { title: "Certificates", href: "/pki/certificates", icon: FileKey },
  { title: "PKI actions", href: "/pki/actions", icon: Wrench },
];

export function isAt(pathname: string, href: string) {
  return pathname === href || pathname.startsWith(`${href}/`);
}

/** What to call the page at `pathname`, and the page it is under, if any. */
export function placeOf(pathname: string) {
  const item = [...NAV, ...ADVANCED].find((i) => isAt(pathname, i.href));
  if (item) return { item, below: pathname !== item.href };
  return pathname === "/profile" ? { title: "Profile" } : {};
}
