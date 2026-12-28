// Whose eyes the app is seen with: chosen on Run and on the canvas, and the
// same on both.

import * as React from "react";
import { keepView, loadView, view } from "./view";

/** Who the app was last seen as, by what they sign in with. */
export function useViewAs() {
  const [person, setPerson] = React.useState(() => view().person);
  React.useEffect(() => {
    loadView().then((v) => setPerson(v.person));
  }, []);
  const choose = (person: string | undefined) => {
    keepView({ person });
    setPerson(person);
  };
  return [person, choose] as const;
}
