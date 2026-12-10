import test from 'node:test';
import assert from 'node:assert/strict';
import {awaitingPresentation} from './presentation.mjs';

test('a transparent surface or the old mode waits; a new bad frame reaches the oracle', () => {
    const old = [[1, 2, 3, 255], [0, 50, 0, 255]];
    assert.equal(awaitingPresentation([[0,0,0,0], [0,0,0,0]], null), 'transparent surface');
    assert.equal(awaitingPresentation(old, old), 'previous lighting mode');
    assert.equal(awaitingPresentation([[1,2,3,255],[4,4,4,0]], old), null);
    assert.equal(awaitingPresentation([[0,0,0,255],[0,0,0,255]], old), null);
});
