import { createServer, type Socket } from "node:net";

/**
 * A mail server that keeps what it gets. Atom sends to it when started with
 * `ATOM_SMTP_HOST=127.0.0.1`, `ATOM_SMTP_TLS=none` and this port.
 */
export async function openMailbox(port: number) {
  const mails: { to: string; text: string }[] = [];
  const server = createServer((socket: Socket) => {
    const say = (line: string) => socket.write(`${line}\r\n`);
    let [to, buffer, body] = ["", "", null as string[] | null];
    socket.on("error", () => {});
    say("220 mailbox");
    socket.on("data", (data) => {
      buffer += data.toString("utf8");
      for (let end = buffer.indexOf("\r\n"); end >= 0; ) {
        const line = buffer.slice(0, end);
        buffer = buffer.slice(end + 2);
        end = buffer.indexOf("\r\n");
        if (body) {
          if (line !== ".") {
            body.push(line);
            continue;
          }
          mails.push({ to, text: decode(body.join("\n")) });
          body = null;
          say("250 kept");
        } else if (/^(EHLO|HELO)/i.test(line)) say("250 mailbox");
        else if (/^RCPT TO:/i.test(line)) {
          to = line.replace(/^.*<(.*)>.*$/, "$1");
          say("250 ok");
        } else if (/^DATA/i.test(line)) {
          body = [];
          say("354 go on");
        } else if (/^QUIT/i.test(line)) socket.end("221 bye\r\n");
        else say("250 ok");
      }
    });
  });
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", resolve);
  });

  return {
    /** The link in the last email to `address`, once it has come. */
    async link(address: string, path: string) {
      for (const until = Date.now() + 10_000; Date.now() < until; ) {
        const found = mails
          .filter((mail) => mail.to === address)
          .map((mail) => mail.text.match(/https?:\/\/[^\s"<>]+/)?.[0])
          .filter((link) => link?.includes(path))
          .at(-1);
        if (found) return found.replaceAll("&amp;", "&");
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      throw new Error(
        `no email to ${address} with a link to ${path}: ${JSON.stringify(mails)}`,
      );
    },
    close: () => new Promise((resolve) => server.close(resolve)),
  };
}

/** Its text as written: long lines come broken up, and some bytes as `=3D`. */
function decode(mail: string) {
  const [head] = mail.split("\n\n");
  const text = mail.slice(head.length);
  if (/^Content-Transfer-Encoding: base64/im.test(head))
    return Buffer.from(text, "base64").toString("utf8");
  if (!/^Content-Transfer-Encoding: quoted-printable/im.test(head)) return text;
  return text
    .replace(/=\n/g, "")
    .replace(/=([0-9A-F]{2})/g, (_, hex) =>
      String.fromCharCode(Number.parseInt(hex, 16)),
    );
}
