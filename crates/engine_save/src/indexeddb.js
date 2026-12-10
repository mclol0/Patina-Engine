// Keep the IndexedDB requests and their transaction in one task. Awaiting unrelated work in a
// readwrite transaction can let the browser commit it before the backup and primary are replaced.
const storeName = 'slots';

function openDatabase(namespace) {
    return new Promise((resolve, reject) => {
        const request = indexedDB.open(`patina.saves.${namespace}`, 1);
        request.onupgradeneeded = () => request.result.createObjectStore(storeName);
        request.onerror = () => reject(request.error);
        request.onblocked = () => reject(new Error('close other tabs to upgrade the save database'));
        request.onsuccess = () => {
            const db = request.result;
            db.onversionchange = () => db.close();
            resolve(db);
        };
    });
}

async function transaction(namespace, mode, perform) {
    const db = await openDatabase(namespace);
    try {
        return await new Promise((resolve, reject) => {
            const tx = db.transaction(storeName, mode, {durability: 'strict'});
            let result;
            let failure;
            tx.oncomplete = () => resolve(result);
            tx.onabort = () => reject(failure || tx.error || new Error('save transaction aborted'));
            const read = perform(tx.objectStore(storeName));
            read.request.onsuccess = () => {
                try { result = read.finish(read.request.result); }
                catch (error) { failure = error; tx.abort(); }
            };
        });
    } finally { db.close(); }
}

function bytesEqual(left, right) {
    if (left == null || right == null) return left == null && right == null;
    return left.length === right.length && left.every((byte, index) => byte === right[index]);
}

export function listSlots(namespace) {
    return transaction(namespace, 'readonly', store => ({request:store.getAllKeys(), finish:keys=>keys}));
}
export function readSlot(namespace, key) {
    return transaction(namespace, 'readonly', store => ({
        request:store.get(key), finish:record => [record?.primary ?? null, record?.backup ?? null]
    }));
}
export function commitSlot(namespace, key, expected, expectedBackup, replacement, rotate) {
    return transaction(namespace, 'readwrite', store => ({
        request:store.get(key),
        finish:record => {
            const primary = record?.primary ?? null;
            const backup = record?.backup ?? null;
            if (!bytesEqual(primary, expected) || !bytesEqual(backup, expectedBackup)) {
                throw new Error('PATINA_SLOT_CONFLICT');
            }
            if (bytesEqual(primary, replacement)) return;
            store.put({primary:replacement, backup:rotate ? primary : backup}, key);
        }
    }));
}
