"use client";

import * as React from "react";

export type LinkProps = Omit<React.ComponentProps<"a">, "href"> & {
  href: string;
  /** Takes the place of the current entry in the browser's history. */
  replace?: boolean;
  /** `false` keeps the page where it is scrolled to. */
  scroll?: boolean;
};

export type NavigateOptions = Pick<LinkProps, "replace" | "scroll">;

/** How the app that shows these components moves between its pages. */
export type Navigation = {
  Link: React.ComponentType<LinkProps>;
  pathname: string;
  search: URLSearchParams;
  navigate: (href: string, options?: NavigateOptions) => void;
};

const NavigationContext = React.createContext<Navigation | null>(null);

export function NavigationProvider({
  value,
  children,
}: {
  value: Navigation;
  children: React.ReactNode;
}) {
  return (
    <NavigationContext.Provider value={value}>
      {children}
    </NavigationContext.Provider>
  );
}

export function useNavigation(): Navigation {
  const navigation = React.useContext(NavigationContext);
  if (!navigation) {
    throw new Error("wrap the page in a NavigationProvider");
  }
  return navigation;
}

export function Link(props: LinkProps) {
  const { Link: Own } = useNavigation();
  return <Own {...props} />;
}
