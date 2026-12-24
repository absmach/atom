import * as React from "react";

/** Whether Studio is part of another program's page (`proton-server
 * --embedded`): it shows the project and works on rows. The files, the agents
 * and the runs are that program's, and the server refuses to touch them. */
export const Embedded = React.createContext(false);
export const useEmbedded = () => React.useContext(Embedded);
