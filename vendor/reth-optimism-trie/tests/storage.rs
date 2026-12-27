//! Common test suite for [`OpProofsStore`] implementations.

use alloy_eips::{BlockNumHash, NumHash, eip1898::BlockWithParent};
use alloy_primitives::{B256, U256};
use reth_optimism_trie::{
    BlockStateDiff, OpProofsInitProvider, OpProofsProviderRO, OpProofsProviderRw,
    OpProofsStorageError, OpProofsStore, db::MdbxProofsStorage,
};
use reth_primitives_traits::Account;
use reth_trie::{
    BranchNodeCompact, HashedPostState, HashedPostStateSorted, HashedStorage, Nibbles,
    hashed_cursor::HashedCursor,
    trie_cursor::TrieCursor,
    updates::{StorageTrieUpdates, TrieUpdates, TrieUpdatesSorted},
};
use tempfile::TempDir;
use test_case::test_case;

/// Helper to create a simple test branch node
fn create_test_branch() -> BranchNodeCompact {
    BranchNodeCompact::new(0b11, 0, 0, vec![], None)
}

/// Helper to create a variant test branch node for comparison tests
fn create_test_branch_variant() -> BranchNodeCompact {
    BranchNodeCompact::new(0b110_0000, 0, 0, vec![], None)
}

fn nibbles_from(vec: Vec<u8>) -> Nibbles {
    Nibbles::from_nibbles_unchecked(vec)
}

fn create_test_account_with_values(nonce: u64, balance: u64, code_hash_byte: u8) -> Account {
    Account {
        nonce,
        balance: U256::from(balance),
        bytecode_hash: Some(B256::repeat_byte(code_hash_byte)),
    }
}

/// Bootstrap a fresh store via the init flow. Equivalent to running the initial-state
/// preparation step in production.
fn bootstrap_anchor<S: OpProofsStore>(storage: &S, anchor: BlockNumHash) {
    let init = storage.initialization_provider().expect("init provider");
    init.set_initial_state_anchor(anchor).expect("set anchor");
    init.commit_initial_state().expect("commit initial state");
    OpProofsInitProvider::commit(init).expect("commit tx");
}

fn create_mdbx_proofs_storage() -> MdbxProofsStorage {
    let path = TempDir::new().unwrap();
    let storage = MdbxProofsStorage::new(path.path()).unwrap();
    bootstrap_anchor(&storage, BlockNumHash { number: 0, hash: B256::ZERO });
    storage
}

/// Test cursor operations on empty trie
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_cursor_empty_trie<S: OpProofsStore>(storage: S) -> Result<(), OpProofsStorageError> {
    let mut cursor = storage.provider_ro().expect("provider ro").account_trie_cursor(100)?;

    // All operations should return None on empty trie
    assert!(cursor.seek_exact(Nibbles::default())?.is_none());
    assert!(cursor.seek(Nibbles::default())?.is_none());
    assert!(cursor.next()?.is_none());
    assert!(cursor.current()?.is_none());

    Ok(())
}

#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_cursor_single_entry<S: OpProofsStore>(storage: S) -> Result<(), OpProofsStorageError> {
    let path = nibbles_from(vec![1, 2, 3]);
    let branch = create_test_branch();

    let init_provider = storage.initialization_provider().expect("provider ro");
    init_provider.store_account_branches(vec![(path, branch)])?;
    init_provider.commit()?;

    let mut cursor = storage.provider_ro().expect("provider ro").account_trie_cursor(100)?;

    let result = cursor.seek_exact(path)?.unwrap();
    assert_eq!(result.0, path);

    assert_eq!(cursor.current()?.unwrap(), path);

    assert!(cursor.next()?.is_none());

    Ok(())
}

/// Test `seek_exact` with empty path
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_seek_exact_empty_path<S: OpProofsStore>(storage: S) -> Result<(), OpProofsStorageError> {
    let path = nibbles_from(vec![]);
    let branch = create_test_branch();

    let init_provider = storage.initialization_provider().expect("provider ro");
    init_provider.store_account_branches(vec![(path, branch)])?;
    init_provider.commit()?;

    let mut cursor = storage.provider_ro().expect("provider ro").account_trie_cursor(100)?;
    let result = cursor.seek_exact(Nibbles::default())?.unwrap();
    assert_eq!(result.0, Nibbles::default());

    Ok(())
}

/// Test seek between existing nodes
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_seek_between_existing_nodes<S: OpProofsStore>(
    storage: S,
) -> Result<(), OpProofsStorageError> {
    let path1 = nibbles_from(vec![1]);
    let path2 = nibbles_from(vec![3]);
    let branch = create_test_branch();

    let init_provider = storage.initialization_provider().expect("provider ro");
    init_provider.store_account_branches(vec![(path1, branch.clone())])?;
    init_provider.store_account_branches(vec![(path2, branch)])?;
    init_provider.commit()?;

    let mut cursor = storage.provider_ro().expect("provider ro").account_trie_cursor(100)?;
    // Seek to path between 1 and 3, should return path 3
    let seek_path = nibbles_from(vec![2]);
    let result = cursor.seek(seek_path)?.unwrap();
    assert_eq!(result.0, path2);

    Ok(())
}

/// Test current after operations
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_current_after_operations<S: OpProofsStore>(storage: S) -> Result<(), OpProofsStorageError> {
    let path1 = nibbles_from(vec![1]);
    let path2 = nibbles_from(vec![2]);
    let branch = create_test_branch();

    let init_provider = storage.initialization_provider().expect("provider ro");
    init_provider.store_account_branches(vec![(path1, branch.clone())])?;
    init_provider.store_account_branches(vec![(path2, branch)])?;
    init_provider.commit()?;

    let mut cursor = storage.provider_ro().expect("provider ro").account_trie_cursor(100)?;

    // Current should be None initially
    assert!(cursor.current()?.is_none());

    // After seek, current should track position
    cursor.seek(path1)?;
    assert_eq!(cursor.current()?.unwrap(), path1);

    // After next, current should update
    cursor.next()?;
    assert_eq!(cursor.current()?.unwrap(), path2);

    Ok(())
}

/// Test account-specific cursor
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_account_specific_cursor<S: OpProofsStore>(storage: S) -> Result<(), OpProofsStorageError> {
    let path = nibbles_from(vec![1, 2]);
    let addr1 = B256::repeat_byte(0x01);
    let addr2 = B256::repeat_byte(0x02);
    let branch = create_test_branch();

    // Store same path for different accounts (using storage branches)
    let init_provider = storage.initialization_provider().expect("provider ro");
    init_provider.store_storage_branches(addr1, vec![(path, branch.clone())])?;
    init_provider.store_storage_branches(addr2, vec![(path, branch)])?;
    init_provider.commit()?;

    // Cursor for addr1 should only see addr1 data
    let mut cursor1 =
        storage.provider_ro().expect("provider ro").storage_trie_cursor(addr1, 100)?;
    let result1 = cursor1.seek_exact(path)?.unwrap();
    assert_eq!(result1.0, path);

    // Cursor for addr2 should only see addr2 data
    let mut cursor2 =
        storage.provider_ro().expect("provider ro").storage_trie_cursor(addr2, 100)?;
    let result2 = cursor2.seek_exact(path)?.unwrap();
    assert_eq!(result2.0, path);

    // Cursor for addr1 should not see addr2 data when iterating
    let mut cursor1_iter =
        storage.provider_ro().expect("provider ro").storage_trie_cursor(addr1, 100)?;
    let mut found_count = 0;
    while cursor1_iter.next()?.is_some() {
        found_count += 1;
    }
    assert_eq!(found_count, 1); // Should only see one entry (for addr1)

    Ok(())
}

/// Test mixed account and state data
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_mixed_account_state_data<S: OpProofsStore>(storage: S) -> Result<(), OpProofsStorageError> {
    let path1 = nibbles_from(vec![1]);
    let path2 = nibbles_from(vec![2]);
    let addr = B256::repeat_byte(0x01);
    let branch = create_test_branch();

    let init_provider = storage.initialization_provider().expect("provider ro");
    init_provider.store_storage_branches(addr, vec![(path1, branch.clone())])?;
    init_provider.store_account_branches(vec![(path2, branch)])?;
    init_provider.commit()?;

    // Account cursor should only see account data
    let mut account_cursor =
        storage.provider_ro().expect("provider ro").storage_trie_cursor(addr, 100)?;
    let mut account_paths = Vec::new();
    while let Some((path, _)) = account_cursor.next()? {
        account_paths.push(path);
    }
    assert_eq!(account_paths.len(), 1);
    assert_eq!(account_paths[0], path1);

    // State cursor should only see state data
    let mut state_cursor = storage.provider_ro().expect("provider ro").account_trie_cursor(100)?;
    let mut state_paths = Vec::new();
    while let Some((path, _)) = state_cursor.next()? {
        state_paths.push(path);
    }
    assert_eq!(state_paths.len(), 1);
    assert_eq!(state_paths[0], path2);

    Ok(())
}

/// Test complex nibble combinations
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_complex_nibble_combinations<S: OpProofsStore>(
    storage: S,
) -> Result<(), OpProofsStorageError> {
    // Test various nibble patterns including edge values
    let paths = vec![
        nibbles_from(vec![0]),
        nibbles_from(vec![0, 15]),
        nibbles_from(vec![15]),
        nibbles_from(vec![15, 0]),
        nibbles_from(vec![7, 8, 9]),
    ];
    let branch = create_test_branch();

    // Store paths in sorted order (init provider requires sorted input, like a real trie walk)
    let mut sorted_paths = paths;
    sorted_paths.sort();
    let init_provider = storage.initialization_provider().expect("provider ro");
    init_provider
        .store_account_branches(sorted_paths.into_iter().map(|p| (p, branch.clone())).collect())?;
    init_provider.commit()?;

    let mut cursor = storage.provider_ro().expect("provider ro").account_trie_cursor(100)?;
    let mut found_paths = Vec::new();
    while let Some((path, _)) = cursor.next()? {
        found_paths.push(path);
    }

    // All paths should be found and in correct order
    assert_eq!(found_paths.len(), 5);

    // Verify specific ordering for edge cases
    assert_eq!(found_paths[0], nibbles_from(vec![0]));
    assert_eq!(found_paths[1], nibbles_from(vec![0, 15]));
    assert_eq!(found_paths[4], nibbles_from(vec![15, 0]));

    Ok(())
}

/// Test account cursor navigation
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_account_cursor_navigation<S: OpProofsStore>(
    storage: S,
) -> Result<(), OpProofsStorageError> {
    let accounts = [
        (B256::repeat_byte(0x01), Account::default()),
        (B256::repeat_byte(0x03), Account::default()),
        (B256::repeat_byte(0x05), Account::default()),
    ];

    let init_provider = storage.initialization_provider().expect("provider rw");
    init_provider.store_hashed_accounts(accounts.to_vec())?;
    init_provider.commit()?;

    let mut cursor = storage.provider_ro().expect("provider ro").account_hashed_cursor(100)?;

    let result = cursor.seek(accounts[1].0)?.unwrap();
    assert_eq!(result.0, accounts[1].0);

    // Test seeking to key that doesn't exist (should return next greater)
    let seek_key = B256::repeat_byte(0x02);
    let result = cursor.seek(seek_key)?.unwrap();
    assert_eq!(result.0, accounts[1].0); // Should find 0x03

    let result = cursor.next()?.unwrap();
    assert_eq!(result.0, accounts[2].0); // Should find 0x05

    assert!(cursor.next()?.is_none());

    Ok(())
}

/// Test storage account isolation
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_storage_account_isolation<S: OpProofsStore>(
    storage: S,
) -> Result<(), OpProofsStorageError> {
    let address1 = B256::repeat_byte(0x01);
    let address2 = B256::repeat_byte(0x02);
    let storage_key = B256::repeat_byte(0x10);

    // Store same storage key for different accounts
    let init_provider = storage.initialization_provider().expect("provider rw");
    init_provider.store_hashed_storages(address1, vec![(storage_key, U256::from(100))])?;
    init_provider.store_hashed_storages(address2, vec![(storage_key, U256::from(200))])?;
    init_provider.commit()?;

    // Verify each account sees only its own storage
    let mut cursor1 =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(address1, 100)?;
    let result1 = cursor1.seek(storage_key)?.unwrap();
    assert_eq!(result1.1, U256::from(100));

    let mut cursor2 =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(address2, 100)?;
    let result2 = cursor2.seek(storage_key)?.unwrap();
    assert_eq!(result2.1, U256::from(200));

    // Verify cursor1 doesn't see address2's storage
    let mut cursor1_iter =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(address1, 100)?;
    let mut count = 0;
    while cursor1_iter.next()?.is_some() {
        count += 1;
    }
    assert_eq!(count, 1); // Should only see one entry

    Ok(())
}

#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_storage_block_versioning<S: OpProofsStore>(storage: S) -> Result<(), OpProofsStorageError> {
    let hashed_address = B256::repeat_byte(0x01);
    let storage_key = B256::repeat_byte(0x10);

    // Set up initial state with value 100 (init_provider writes current-state only)
    let init_provider = storage.initialization_provider().expect("provider rw");
    init_provider.store_hashed_storages(hashed_address, vec![(storage_key, U256::from(100))])?;
    init_provider.commit()?;

    // Apply a block-level update at block 100 that changes the value to 200.
    // This records changeset (old=100) + history bitmap + updates current state.
    let mut block_state_diff_post_state = HashedPostState::default();
    let mut hashed_storage = HashedStorage::default();
    hashed_storage.storage.insert(storage_key, U256::from(200));
    block_state_diff_post_state.storages.insert(hashed_address, hashed_storage);

    let block_ref = BlockWithParent::new(B256::ZERO, NumHash::new(100, B256::repeat_byte(0x96)));
    let block_state_diff = BlockStateDiff {
        sorted_trie_updates: TrieUpdatesSorted::default(),
        sorted_post_state: block_state_diff_post_state.into_sorted(),
    };
    let provider_rw = storage.provider_rw().expect("provider rw");
    provider_rw.store_trie_updates(block_ref, block_state_diff)?;
    provider_rw.commit()?;

    // Cursor with max_block_number=75 should see old value (before block 100 update)
    let mut cursor75 =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(hashed_address, 75)?;
    let result75 = cursor75.seek(storage_key)?.unwrap();
    assert_eq!(result75.1, U256::from(100));

    // Cursor with max_block_number=150 should see new value (after block 100 update)
    let mut cursor150 =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(hashed_address, 150)?;
    let result150 = cursor150.seek(storage_key)?.unwrap();
    assert_eq!(result150.1, U256::from(200));

    Ok(())
}

/// Test that zero values are skipped during iteration
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_storage_cursor_skips_zero_values<S: OpProofsStore>(
    storage: S,
) -> Result<(), OpProofsStorageError> {
    let hashed_address = B256::repeat_byte(0x01);

    // Create a mix of non-zero and zero value storage slots
    let storage_slots = vec![
        (B256::repeat_byte(0x10), U256::from(100)), // Non-zero
        (B256::repeat_byte(0x20), U256::ZERO),      // Zero value - should be skipped
        (B256::repeat_byte(0x30), U256::from(300)), // Non-zero
        (B256::repeat_byte(0x40), U256::ZERO),      // Zero value - should be skipped
        (B256::repeat_byte(0x50), U256::from(500)), // Non-zero
    ];

    let init_provider = storage.initialization_provider().expect("provider rw");
    init_provider.store_hashed_storages(hashed_address, storage_slots)?;
    init_provider.commit()?;

    let mut cursor =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(hashed_address, 100)?;
    let mut found_slots = Vec::new();
    while let Some((key, value)) = cursor.next()? {
        found_slots.push((key, value));
    }

    assert_eq!(found_slots.len(), 3, "Zero values should be skipped during iteration");

    assert_eq!(found_slots[0], (B256::repeat_byte(0x10), U256::from(100)));
    assert_eq!(found_slots[1], (B256::repeat_byte(0x30), U256::from(300)));
    assert_eq!(found_slots[2], (B256::repeat_byte(0x50), U256::from(500)));

    // Seeking to a zero-value slot skips to the next non-zero value
    let mut seek_cursor =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(hashed_address, 100)?;
    assert_eq!(
        seek_cursor.seek(B256::repeat_byte(0x20))?,
        Some((B256::repeat_byte(0x30), U256::from(300)))
    );

    Ok(())
}

#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_empty_cursors<S: OpProofsStore>(storage: S) -> Result<(), OpProofsStorageError> {
    let mut account_cursor =
        storage.provider_ro().expect("provider ro").account_hashed_cursor(100)?;
    assert!(account_cursor.seek(B256::repeat_byte(0x01))?.is_none());
    assert!(account_cursor.next()?.is_none());

    let mut storage_cursor = storage
        .provider_ro()
        .expect("provider ro")
        .storage_hashed_cursor(B256::repeat_byte(0x01), 100)?;
    assert!(storage_cursor.seek(B256::repeat_byte(0x10))?.is_none());
    assert!(storage_cursor.next()?.is_none());

    Ok(())
}

/// Test explicit storage deletions in [`HashedPostState`].
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_store_trie_updates_with_deleted_storage<S: OpProofsStore>(
    storage: S,
) -> Result<(), OpProofsStorageError> {
    let hashed_address = B256::repeat_byte(0x01);
    let block_ref = BlockWithParent::new(B256::ZERO, NumHash::new(100, B256::repeat_byte(0x96)));

    let storage_slots = vec![
        (B256::repeat_byte(0x10), U256::from(100)),
        (B256::repeat_byte(0x20), U256::from(200)),
        (B256::repeat_byte(0x30), U256::from(300)),
        (B256::repeat_byte(0x40), U256::from(400)),
    ];

    let init_provider = storage.initialization_provider().expect("provider rw");
    init_provider.store_hashed_storages(hashed_address, storage_slots.clone())?;
    init_provider.commit()?;

    let mut cursor75 =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(hashed_address, 75)?;
    let mut found_slots = Vec::new();
    while let Some((key, value)) = cursor75.next()? {
        found_slots.push((key, value));
    }
    assert_eq!(found_slots.len(), 4, "All storage slots should be present before wipe");
    assert_eq!(found_slots[0], (B256::repeat_byte(0x10), U256::from(100)));
    assert_eq!(found_slots[1], (B256::repeat_byte(0x20), U256::from(200)));
    assert_eq!(found_slots[2], (B256::repeat_byte(0x30), U256::from(300)));
    assert_eq!(found_slots[3], (B256::repeat_byte(0x40), U256::from(400)));

    // Delete every storage slot at block 100.
    let mut post_state = HashedPostState::default();
    let deleted_storage =
        HashedStorage::from_iter(storage_slots.iter().map(|(slot, _)| (*slot, U256::ZERO)));
    post_state.storages.insert(hashed_address, deleted_storage);

    let block_state_diff = BlockStateDiff {
        sorted_trie_updates: TrieUpdatesSorted::default(),
        sorted_post_state: post_state.into_sorted(),
    };

    let provider_rw = storage.provider_rw().expect("provider rw");
    provider_rw.store_trie_updates(block_ref, block_state_diff)?;
    provider_rw.commit()?;

    // After wiping, cursor at block 150 should see NO storage values
    let mut cursor150 =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(hashed_address, 150)?;
    let mut found_slots_after_wipe = Vec::new();
    while let Some((key, value)) = cursor150.next()? {
        found_slots_after_wipe.push((key, value));
    }

    assert_eq!(
        found_slots_after_wipe.len(),
        0,
        "All storage slots should be deleted after wipe. Found: {:?}",
        found_slots_after_wipe
    );

    // Verify cursor at block 75 (before wipe) still sees all values
    let mut cursor75_after =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(hashed_address, 75)?;
    let mut found_slots_before_wipe = Vec::new();
    while let Some((key, value)) = cursor75_after.next()? {
        found_slots_before_wipe.push((key, value));
    }
    assert_eq!(
        found_slots_before_wipe.len(),
        4,
        "All storage slots should still be present when querying before wipe block"
    );

    Ok(())
}

/// Test that `replace_updates` properly applies hashed/trie storage updates to the DB
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_replace_updates_applies_all_updates<S: OpProofsStore>(
    storage: S,
) -> Result<(), OpProofsStorageError> {
    let block_ref_50 = BlockWithParent::new(B256::ZERO, NumHash::new(50, B256::repeat_byte(0x96)));

    // ========== Setup: Store initial state at blocks 50, 100, 101 ==========
    let initial_account_addr = B256::repeat_byte(0x10);
    let initial_account = create_test_account_with_values(1, 1000, 0xAA);

    let initial_storage_addr = B256::repeat_byte(0x20);
    let initial_storage_slot = B256::repeat_byte(0x01);
    let initial_storage_value = U256::from(100);

    let initial_branch_path = nibbles_from(vec![1, 2, 3]);
    let initial_branch = create_test_branch();

    // Store initial data at block 50
    let mut initial_trie_updates_50 = TrieUpdates::default();
    initial_trie_updates_50.account_nodes.insert(initial_branch_path, initial_branch.clone());

    let mut initial_post_state_50 = HashedPostState::default();
    initial_post_state_50.accounts.insert(initial_account_addr, Some(initial_account));

    let initial_diff_50 = BlockStateDiff {
        sorted_trie_updates: initial_trie_updates_50.into_sorted(),
        sorted_post_state: initial_post_state_50.into_sorted(),
    };
    let provider_rw = storage.provider_rw().expect("provider rw");
    provider_rw.store_trie_updates(block_ref_50, initial_diff_50)?;
    provider_rw.commit()?;

    // Store data at block 100 (common block)
    let mut initial_trie_updates_100 = TrieUpdates::default();
    let common_branch_path = nibbles_from(vec![4, 5, 6]);
    initial_trie_updates_100.account_nodes.insert(common_branch_path, initial_branch.clone());

    let mut initial_post_state_100 = HashedPostState::default();
    let mut initial_storage_100 = HashedStorage::default();
    initial_storage_100.storage.insert(initial_storage_slot, initial_storage_value);
    initial_post_state_100.storages.insert(initial_storage_addr, initial_storage_100);

    let initial_diff_100 = BlockStateDiff {
        sorted_trie_updates: initial_trie_updates_100.into_sorted(),
        sorted_post_state: initial_post_state_100.into_sorted(),
    };

    let block_ref_100 =
        BlockWithParent::new(block_ref_50.block.hash, NumHash::new(100, B256::repeat_byte(0x97)));

    let provider_rw = storage.provider_rw().expect("provider rw");
    provider_rw.store_trie_updates(block_ref_100, initial_diff_100)?;
    provider_rw.commit()?;

    // Store data at block 101 (will be replaced)
    let mut initial_trie_updates_101 = TrieUpdates::default();
    let old_branch_path = nibbles_from(vec![7, 8, 9]);
    initial_trie_updates_101.account_nodes.insert(old_branch_path, initial_branch);

    let mut initial_post_state_101 = HashedPostState::default();
    let old_account_addr = B256::repeat_byte(0x30);
    let old_account = create_test_account_with_values(99, 9999, 0xFF);
    initial_post_state_101.accounts.insert(old_account_addr, Some(old_account));

    let initial_diff_101 = BlockStateDiff {
        sorted_trie_updates: initial_trie_updates_101.into_sorted(),
        sorted_post_state: initial_post_state_101.into_sorted(),
    };
    let block_ref_101 =
        BlockWithParent::new(block_ref_100.block.hash, NumHash::new(101, B256::repeat_byte(0x98)));
    let provider_rw = storage.provider_rw().expect("provider rw");
    provider_rw.store_trie_updates(block_ref_101, initial_diff_101)?;
    provider_rw.commit()?;

    let block_ref_102 =
        BlockWithParent::new(block_ref_101.block.hash, NumHash::new(102, B256::repeat_byte(0x99)));

    // ========== Verify initial state exists ==========
    let mut cursor_initial = storage.provider_ro().expect("provider ro").account_trie_cursor(75)?;
    assert!(
        cursor_initial.seek_exact(initial_branch_path)?.is_some(),
        "Initial branch should exist before replace"
    );

    let mut cursor_old = storage.provider_ro().expect("provider ro").account_trie_cursor(150)?;
    assert!(
        cursor_old.seek_exact(old_branch_path)?.is_some(),
        "Old branch at block 101 should exist before replace"
    );

    let mut account_cursor_old =
        storage.provider_ro().expect("provider ro").account_hashed_cursor(150)?;
    assert!(
        account_cursor_old.seek(old_account_addr)?.is_some(),
        "Old account at block 101 should exist before replace"
    );

    // ========== Call replace_updates to replace blocks after 100 ==========
    let mut blocks_to_add: Vec<(BlockWithParent, BlockStateDiff)> = Vec::default();

    // New data for block 101
    let new_account_addr = B256::repeat_byte(0x40);
    let new_account = create_test_account_with_values(5, 5000, 0xCC);

    let new_storage_addr = B256::repeat_byte(0x50);
    let new_storage_slot = B256::repeat_byte(0x02);
    let new_storage_value = U256::from(999);

    let new_branch_path = nibbles_from(vec![10, 11, 12]);
    let new_branch = create_test_branch_variant();

    let storage_branch_path = nibbles_from(vec![5, 5]);
    let storage_hashed_addr = B256::repeat_byte(0x60);

    let mut new_trie_updates = TrieUpdates::default();
    new_trie_updates.account_nodes.insert(new_branch_path, new_branch.clone());

    // Add storage trie updates
    let mut storage_trie = StorageTrieUpdates::default();
    storage_trie.storage_nodes.insert(storage_branch_path, new_branch.clone());
    new_trie_updates.insert_storage_updates(storage_hashed_addr, storage_trie);

    let mut new_post_state = HashedPostState::default();
    new_post_state.accounts.insert(new_account_addr, Some(new_account));

    let mut new_storage = HashedStorage::default();
    new_storage.storage.insert(new_storage_slot, new_storage_value);
    new_post_state.storages.insert(new_storage_addr, new_storage);

    blocks_to_add.push((
        block_ref_101,
        BlockStateDiff {
            sorted_trie_updates: new_trie_updates.into_sorted(),
            sorted_post_state: new_post_state.into_sorted(),
        },
    ));

    // New data for block 102
    let block_102_account_addr = B256::repeat_byte(0x70);
    let block_102_account = create_test_account_with_values(10, 10000, 0xDD);

    let mut trie_updates_102 = TrieUpdates::default();
    let block_102_branch_path = nibbles_from(vec![15, 14, 13]);
    trie_updates_102.account_nodes.insert(block_102_branch_path, new_branch);

    let mut post_state_102 = HashedPostState::default();
    post_state_102.accounts.insert(block_102_account_addr, Some(block_102_account));

    blocks_to_add.push((
        block_ref_102,
        BlockStateDiff {
            sorted_trie_updates: trie_updates_102.into_sorted(),
            sorted_post_state: post_state_102.into_sorted(),
        },
    ));

    let provider_rw = storage.provider_rw().expect("provider rw");
    provider_rw.replace_updates(BlockNumHash::new(100, block_ref_100.block.hash), blocks_to_add)?;
    provider_rw.commit()?;
    // ========== Verify that data up to block 100 still exists ==========
    let mut cursor_50 = storage.provider_ro().expect("provider ro").account_trie_cursor(75)?;
    assert!(
        cursor_50.seek_exact(initial_branch_path)?.is_some(),
        "Block 50 branch should still exist after replace"
    );

    let mut cursor_100 = storage.provider_ro().expect("provider ro").account_trie_cursor(100)?;
    assert!(
        cursor_100.seek_exact(common_branch_path)?.is_some(),
        "Block 100 branch should still exist after replace"
    );

    let mut storage_cursor_100 = storage
        .provider_ro()
        .expect("provider ro")
        .storage_hashed_cursor(initial_storage_addr, 100)?;
    let result_100 = storage_cursor_100.seek(initial_storage_slot)?;
    assert_eq!(
        result_100.unwrap().1,
        initial_storage_value,
        "Block 100 storage value should be unchanged"
    );

    // ========== Verify that old data after block 100 is gone ==========
    let mut cursor_old_gone =
        storage.provider_ro().expect("provider ro").account_trie_cursor(150)?;
    assert!(
        cursor_old_gone.seek_exact(old_branch_path)?.is_none(),
        "Old branch at block 101 should be removed after replace"
    );

    let mut account_cursor_old_gone =
        storage.provider_ro().expect("provider ro").account_hashed_cursor(150)?;
    let old_acc_result = account_cursor_old_gone.seek(old_account_addr)?;
    assert!(
        old_acc_result.is_none() || old_acc_result.unwrap().0 != old_account_addr,
        "Old account at block 101 should be removed after replace"
    );

    // ========== Verify new data is properly accessible via cursors ==========

    // Verify new account branch nodes
    let mut trie_cursor = storage.provider_ro().expect("provider ro").account_trie_cursor(150)?;
    let branch_result = trie_cursor.seek_exact(new_branch_path)?;
    assert!(branch_result.is_some(), "New account branch should be accessible via cursor");

    // Verify new storage branch nodes
    let mut storage_trie_cursor = storage
        .provider_ro()
        .expect("provider ro")
        .storage_trie_cursor(storage_hashed_addr, 150)?;
    let storage_branch_result = storage_trie_cursor.seek_exact(storage_branch_path)?;
    assert!(storage_branch_result.is_some(), "New storage branch should be accessible via cursor");

    // Verify new hashed accounts
    let mut account_cursor =
        storage.provider_ro().expect("provider ro").account_hashed_cursor(150)?;
    let account_result = account_cursor.seek(new_account_addr)?;
    assert_eq!(account_result.as_ref().unwrap().0, new_account_addr);
    assert_eq!(account_result.as_ref().unwrap().1.nonce, new_account.nonce);
    assert_eq!(account_result.as_ref().unwrap().1.balance, new_account.balance);
    assert_eq!(account_result.as_ref().unwrap().1.bytecode_hash, new_account.bytecode_hash);

    // Verify new hashed storages
    let mut storage_cursor =
        storage.provider_ro().expect("provider ro").storage_hashed_cursor(new_storage_addr, 150)?;
    let storage_result = storage_cursor.seek(new_storage_slot)?;
    assert_eq!(storage_result.as_ref().unwrap().0, new_storage_slot);
    assert_eq!(storage_result.as_ref().unwrap().1, new_storage_value);

    // Verify block 102 data
    let mut trie_cursor_102 =
        storage.provider_ro().expect("provider ro").account_trie_cursor(150)?;
    let branch_result_102 = trie_cursor_102.seek_exact(block_102_branch_path)?;
    assert!(branch_result_102.is_some(), "Block 102 branch should be accessible");

    let mut account_cursor_102 =
        storage.provider_ro().expect("provider ro").account_hashed_cursor(150)?;
    let account_result_102 = account_cursor_102.seek(block_102_account_addr)?;
    assert_eq!(account_result_102.as_ref().unwrap().0, block_102_account_addr);
    assert_eq!(account_result_102.as_ref().unwrap().1.nonce, block_102_account.nonce);

    Ok(())
}

/// Test that pure deletions (nodes only in `removed_nodes`) are properly stored
#[test_case(create_mdbx_proofs_storage(); "Mdbx")]
fn test_pure_deletions_stored_correctly<S: OpProofsStore>(
    storage: S,
) -> Result<(), OpProofsStorageError> {
    // ========== Setup: Store initial branch nodes at block 50 ==========
    let account_path1 = nibbles_from(vec![1, 2, 3]);
    let account_path2 = nibbles_from(vec![4, 5, 6]);
    let storage_path1 = nibbles_from(vec![7, 8, 9]);
    let storage_path2 = nibbles_from(vec![10, 11, 12]);
    let storage_address = B256::repeat_byte(0x42);

    let initial_branch = create_test_branch();

    let mut initial_trie_updates = TrieUpdates::default();
    initial_trie_updates.account_nodes.insert(account_path1, initial_branch.clone());
    initial_trie_updates.account_nodes.insert(account_path2, initial_branch.clone());

    let mut storage_trie = StorageTrieUpdates::default();
    storage_trie.storage_nodes.insert(storage_path1, initial_branch.clone());
    storage_trie.storage_nodes.insert(storage_path2, initial_branch);
    initial_trie_updates.insert_storage_updates(storage_address, storage_trie);

    let initial_diff = BlockStateDiff {
        sorted_trie_updates: initial_trie_updates.into_sorted(),
        sorted_post_state: HashedPostStateSorted::default(),
    };

    let block_ref_50 = BlockWithParent::new(B256::ZERO, NumHash::new(50, B256::repeat_byte(0x96)));

    let provider_rw = storage.provider_rw().expect("provider rw");
    provider_rw.store_trie_updates(block_ref_50, initial_diff)?;
    provider_rw.commit()?;

    // Verify initial state exists at block 75
    let mut cursor_75 = storage.provider_ro().expect("provider ro").account_trie_cursor(75)?;
    assert!(
        cursor_75.seek_exact(account_path1)?.is_some(),
        "Initial account branch 1 should exist at block 75"
    );
    assert!(
        cursor_75.seek_exact(account_path2)?.is_some(),
        "Initial account branch 2 should exist at block 75"
    );

    let mut storage_cursor_75 =
        storage.provider_ro().expect("provider ro").storage_trie_cursor(storage_address, 75)?;
    assert!(
        storage_cursor_75.seek_exact(storage_path1)?.is_some(),
        "Initial storage branch 1 should exist at block 75"
    );
    assert!(
        storage_cursor_75.seek_exact(storage_path2)?.is_some(),
        "Initial storage branch 2 should exist at block 75"
    );

    // ========== At block 100: Mark paths as deleted (ONLY in removed_nodes) ==========
    let mut deletion_trie_updates = TrieUpdates::default();

    deletion_trie_updates.removed_nodes.insert(account_path1);

    let mut deletion_storage_trie = StorageTrieUpdates::default();
    deletion_storage_trie.removed_nodes.insert(storage_path1);
    deletion_trie_updates.insert_storage_updates(storage_address, deletion_storage_trie);

    let deletion_diff = BlockStateDiff {
        sorted_trie_updates: deletion_trie_updates.into_sorted(),
        sorted_post_state: HashedPostStateSorted::default(),
    };

    let block_ref_100 =
        BlockWithParent::new(B256::repeat_byte(0x96), NumHash::new(100, B256::repeat_byte(0x97)));

    let provider_rw = storage.provider_rw().expect("provider rw");
    provider_rw.store_trie_updates(block_ref_100, deletion_diff)?;
    provider_rw.commit()?;

    // ========== Verify that deleted nodes return None at block 150 ==========

    let mut cursor_150 = storage.provider_ro().expect("provider ro").account_trie_cursor(150)?;
    let account_result = cursor_150.seek_exact(account_path1)?;
    assert!(account_result.is_none(), "Deleted account branch should return None at block 150");

    let account_result2 = cursor_150.seek_exact(account_path2)?;
    assert!(
        account_result2.is_some(),
        "Non-deleted account branch should still exist at block 150"
    );

    let mut storage_cursor_150 =
        storage.provider_ro().expect("provider ro").storage_trie_cursor(storage_address, 150)?;
    let storage_result = storage_cursor_150.seek_exact(storage_path1)?;
    assert!(storage_result.is_none(), "Deleted storage branch should return None at block 150");

    let storage_result2 = storage_cursor_150.seek_exact(storage_path2)?;
    assert!(
        storage_result2.is_some(),
        "Non-deleted storage branch should still exist at block 150"
    );

    // ========== Verify that the nodes still exist at block 75 (before deletion) ==========
    let mut cursor_75_after =
        storage.provider_ro().expect("provider ro").account_trie_cursor(75)?;
    assert!(
        cursor_75_after.seek_exact(account_path1)?.is_some(),
        "Deleted node should still exist at block 75 (before deletion)"
    );

    let mut storage_cursor_75_after =
        storage.provider_ro().expect("provider ro").storage_trie_cursor(storage_address, 75)?;
    assert!(
        storage_cursor_75_after.seek_exact(storage_path1)?.is_some(),
        "Deleted storage node should still exist at block 75 (before deletion)"
    );

    // ========== Verify iteration skips deleted nodes ==========
    let mut cursor_iter = storage.provider_ro().expect("provider ro").account_trie_cursor(150)?;
    let mut found_paths = Vec::new();
    while let Some((path, _)) = cursor_iter.next()? {
        found_paths.push(path);
    }

    assert!(!found_paths.contains(&account_path1), "Iteration should skip deleted node");
    assert!(found_paths.contains(&account_path2), "Iteration should include non-deleted node");

    Ok(())
}
