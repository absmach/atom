"use client";

import type * as React from "react";
import Markdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { cn } from "./cn";
import { remarkGuide } from "./markdown-guide";
import { Link } from "./navigation";

const LOOK =
  "min-w-0 text-sm leading-relaxed break-words [&_:is(p,ul,ol,pre,table,blockquote)]:my-3 [&>:first-child]:mt-0 [&>:last-child]:mb-0 [&_:is(ul,ol)]:pl-5 [&_ul]:list-disc [&_ol]:list-decimal [&_li]:my-1 [&_h1]:text-xl [&_h2]:mt-7 [&_h2]:text-lg [&_h3]:mt-5 [&_h3]:text-base [&_:is(h1,h2,h3,h4)]:font-semibold [&_blockquote]:border-l-2 [&_blockquote]:pl-3 [&_code]:rounded [&_code]:bg-muted [&_code]:px-1 [&_code]:font-mono [&_code]:text-[0.9em] [&_pre]:overflow-x-auto [&_pre]:rounded-lg [&_pre]:border [&_pre]:bg-muted [&_pre]:p-3 [&_pre_code]:p-0 [&_:is(th,td)]:border [&_:is(th,td)]:px-2 [&_:is(th,td)]:py-1 [&_:is(th,td)]:text-left [&_table]:block [&_table]:overflow-x-auto";

const GUIDE =
  "[&_:is(h2,h3)]:scroll-mt-4 [&_details]:my-3 [&_details]:rounded-lg [&_details]:border [&_details]:bg-card [&_details]:px-4 [&_details]:py-2 [&_summary]:cursor-pointer [&_summary]:font-medium [&_details[open]>summary]:mb-3 [&_blockquote]:border-link [&_blockquote]:text-muted-foreground [&_th]:bg-muted";

/** Markdown as it reads. HTML in it is shown, not used. */
export function MarkdownText({
  text,
  className,
  href = (to) => to,
  picture,
}: {
  text: string;
  className?: string;
  /** Where a link leads here; none leaves it as text. */
  href?: (to: string) => string | null;
  /** For a guide of our own, not for what an agent wrote: shows its pictures,
   * its `<details>` as parts that open, and gives its headings ids. */
  picture?: (src: string, alt: string) => React.ReactNode;
}) {
  const components: Components = {
    a({ href: to = "", children }) {
      const here = href(to);
      if (!here) return <span>{children}</span>;
      const look = "text-link underline underline-offset-2";
      return here.startsWith("/") ? (
        <Link href={here} className={look}>
          {children}
        </Link>
      ) : (
        <a href={here} target="_blank" rel="noreferrer" className={look}>
          {children}
        </a>
      );
    },
    // An agent's text may name a picture anywhere: say so, load nothing.
    img: ({ src, alt = "" }) =>
      (typeof src === "string" && picture?.(src, alt)) || <span>{alt}</span>,
  };
  return (
    <div className={cn(LOOK, picture && GUIDE, className)}>
      <Markdown
        remarkPlugins={picture ? [remarkGfm, remarkGuide] : [remarkGfm]}
        components={components}
      >
        {text}
      </Markdown>
    </div>
  );
}
