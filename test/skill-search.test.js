import test from 'node:test';
import assert from 'node:assert/strict';
import { searchSkills } from '../public/skill-search.js';

const names = (skills, query) => searchSkills(skills, query).map(({ name }) => name);

test('name matches rank ahead of metadata, instructions and typos', () => {
  const skills = [
    { name: 'check-grililng' },
    { name: 'manual', content: 'Use grilling to check assumptions.' },
    { name: 'notes', tags: ['grilling'] },
    { name: 'dogrilling' },
    { name: 'daily-grilling' },
    { name: 'grilling-extra' },
    { name: 'grilling' }
  ];
  assert.deepEqual(names(skills, 'grilling'), [
    'grilling', 'grilling-extra', 'daily-grilling', 'dogrilling', 'notes', 'manual', 'check-grililng'
  ]);
});

test('search normalizes terms and requires every term to match', () => {
  const skills = [
    { name: 'review-diseño', description: 'Interface feedback' },
    { name: 'design-pairing', category: 'Review' },
    { name: 'design-audit', description: 'Check layouts' }
  ];
  assert.deepEqual(names(skills, 'RÉVIEW / diséno'), ['review-diseño']);
  assert.deepEqual(names(skills, 'design review'), ['design-pairing']);
  assert.deepEqual(names(skills, 'review operations'), []);
});

test('one typo per name term handles each edit type and excludes short or distant matches', () => {
  const skills = [{ name: 'grilling' }, { name: 'code' }];
  for (const query of ['grililng', 'griling', 'grillling', 'grilleng'])
    assert.deepEqual(names(skills, query), ['grilling']);
  for (const query of ['grxllxng', 'cde', 'codx deploy'])
    assert.deepEqual(names(skills, query), []);
});

test('empty queries sort alphabetically and equal matches have a stable order', () => {
  const skills = [{ name: 'review', path: '/b', id: '3' }, { name: 'audit', id: '4' },
    { name: 'review', path: '/a', id: '2' }, { name: 'review', path: '/a', id: '1' }];
  assert.deepEqual(searchSkills(skills, '').map(({ id }) => id), ['4', '1', '2', '3']);
  assert.deepEqual(searchSkills([...skills].reverse(), 'review').map(({ id }) => id), ['1', '2', '3']);
});

test('instruction text is searchable after edits', () => {
  const skill = { name: 'audit', content: 'Check accessibility.' };
  assert.deepEqual(names([skill], 'accessibility'), ['audit']);
  skill.content = 'Check typography.';
  assert.deepEqual(names([skill], 'accessibility'), []);
  assert.deepEqual(names([skill], 'typography'), ['audit']);
});
