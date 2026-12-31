import { expect, test } from 'claude-code/testing'
import { parseWho, roleSection } from '../hooks/role'

const reply = {
  ok: true,
  pane: 7,
  role: 'scout',
  parent: 3,
  depth: 2,
  mode: 'automode',
  worktree: 'wt-scout',
  can_spawn: true,
  deny: [],
  item: 'M9',
  files: ['src/a.rs'],
}

test('shared is read from whoami and is false when absent', async () => {
  expect(parseWho(reply)!.shared).toBe(false)
  expect(parseWho({ ...reply, shared: true })!.shared).toBe(true)
})

test('a shared pane is told nothing that is true of one pane only', async () => {
  const text = roleSection(parseWho({ ...reply, shared: true })!)
  for (const own of ['pane 7', 'scout', 'pane 3', 'depth', 'automode', 'M9', 'src/a.rs', 'wt-scout', 'spawn']) {
    expect(text).not.toContain(own)
  }
  expect(text).toContain('This session is shared')
  expect(text).toContain('authoritative')
  expect(text).toContain('read but edit nothing')
  expect(text).toContain('[atrium: from <who>]')
  expect(text).toContain('[atrium bus #')
  // Every pane forked from it gets the same words.
  expect(roleSection(parseWho({ ok: true, pane: 1, shared: true })!)).toBe(text)
})

test('a pane that is not shared is still told who it is', async () => {
  const text = roleSection(parseWho({ ...reply, shared: false })!)
  expect(text).toContain('as pane 7, role "scout", depth 2, spawned by pane 3')
  expect(text).not.toContain('This session is shared')
})
