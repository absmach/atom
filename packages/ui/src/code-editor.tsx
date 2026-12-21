"use client";

import type { ReactCodeMirrorProps } from "@uiw/react-codemirror";
import * as React from "react";

const CodeMirror = React.lazy(() => import("@uiw/react-codemirror"));

/** CodeMirror, loaded when first shown. It brings no colours of its own: add
 * `codeTheme` to the extensions. */
export function CodeEditor(props: ReactCodeMirrorProps) {
  return (
    <React.Suspense fallback={null}>
      <CodeMirror theme="none" {...props} />
    </React.Suspense>
  );
}
