const fs = require('fs');
const admin = db.getSiblingDB('admin');
const fixture = db.getSiblingDB('fixture');
const seedPassword = fs.readFileSync('/fixture/seed-password', 'utf8');
admin.createUser({user: 'fixture_seed', pwd: seedPassword, roles: ['root']});
assert(admin.auth('fixture_seed', seedPassword));
fixture.allowed.insertOne({_id: 1, value: 'fixture-value'});
fixture.private.insertOne({_id: 1, value: 'private-fixture'});
fixture.createRole({
    role: 'read_one_collection',
    privileges: [{resource: {db: 'fixture', collection: 'allowed'}, actions: ['find']}],
    roles: []
});
admin.createUser({
    user: 'fixture_reader',
    pwd: fs.readFileSync('/fixture/reader-password', 'utf8'),
    roles: [{role: 'read_one_collection', db: 'fixture'}]
});
