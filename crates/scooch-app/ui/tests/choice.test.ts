import assert from 'node:assert/strict';
import { test } from 'node:test';
import { choose } from '../src/parts/choice.ts';

const startAgain = 'Start again';
const toggleOff = 'Turn off';
const again = (command: 'turn-on' | 'turn-off') => (command === 'turn-off' ? 'Turn off again' : 'Turn on again');
const never = () => null;

test('a failed Turn off with the Stopped problem offers Turn off alone', () => {
  assert.deepEqual(choose('turn-off', startAgain, toggleOff, again), { toggle: 'Turn off again', fix: null });
});

test('a failed Turn on offers Turn on alone', () => {
  assert.deepEqual(choose('turn-on', startAgain, 'Turn on', again), { toggle: 'Turn on again', fix: null });
});

test('a failed Turn on that cannot be tried again offers the problem fix alone', () => {
  assert.deepEqual(choose('turn-on', 'Open normally', null, never), { toggle: null, fix: 'Open normally' });
});

test('a failed fix offers that same fix alone', () => {
  assert.deepEqual(choose('fix', 'Move to Applications', null, again), { toggle: null, fix: 'Move to Applications' });
  assert.deepEqual(choose('fix', startAgain, toggleOff, again), { toggle: null, fix: startAgain });
});

test('a failed switch or picture keeps the problem fix out of the line', () => {
  assert.deepEqual(choose('other', startAgain, toggleOff, again), { toggle: toggleOff, fix: null });
  assert.deepEqual(choose('other', 'Move to Applications', null, again), { toggle: null, fix: 'Move to Applications' });
});

test('with no failure the problem fix sits in the line and the toggle stays in the top bar', () => {
  assert.deepEqual(choose(null, startAgain, toggleOff, again), { toggle: toggleOff, fix: startAgain });
  assert.deepEqual(choose(null, null, toggleOff, again), { toggle: toggleOff, fix: null });
});
