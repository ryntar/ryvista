/** A name for a database nobody has given one: the server it is behind, or its address. Of several behind one server each has its own. */
export const nameFor = (url: string, ssh: string, taken: string[]) => {
  const server = ssh.replace(/^(ssh:\/\/)?([^@]*@)?/, '')
  const address = url.replace(/^.*:\/\//, '').replace(/\/+$/, '')
  return !server ? address : taken.includes(server) ? `${server} ${address}` : server
}
