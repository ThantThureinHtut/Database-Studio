//! Runs inside each server's disposable TLS fixture. Use the same request,
//! review grid and one-shot approval path as the native dialog.
use super::*;

pub(super) async fn exercise(draft: &ProfileDraft, session: impl Fn() -> ReadSession) {
    let inspect = |sql: &str| {
        Request::new(draft.clone(), session(), sql)
            .unwrap()
            .start()
            .unwrap()
            .finish()
    };
    let submit = |review: Review| {
        let name = review.req.table().to_owned();
        review.approve(&name).unwrap().finish()
    };
    let insert = "INSERT INTO review_items (id,label,qty) SELECT a.id, UPPER(a.label), a.qty + COALESCE(b.qty,2)*2 FROM input_rows a LEFT OUTER JOIN input_rows b ON b.id=a.id AND b.id=1 WHERE a.id<=2";
    let preview = inspect(insert).await.expect("left insert");
    assert_eq!((preview.matched(), preview.affected()), (2, 2));
    assert_eq!(preview.display(0)[2], ("—".into(), "30".into()));
    assert_eq!(preview.display(1)[2], ("—".into(), "24".into()));
    assert_eq!(
        inspect("DELETE FROM review_items")
            .await
            .unwrap()
            .affected(),
        0
    );
    assert_eq!(submit(preview).await, Ok(2));
    // Project the missing side directly, including its ordinarily non-null key.
    let missing=inspect("INSERT INTO review_items(id,label,qty) SELECT a.id+1, CONCAT(a.label,'x'),b.id FROM input_rows b RIGHT JOIN input_rows a ON b.id=a.id AND b.id=1 WHERE a.id=3").await.unwrap();
    assert_eq!(missing.display(0)[2].1, "NULL");
    assert_eq!(missing.display(0)[1].1, "'Bx'");
    assert_eq!(submit(missing).await, Ok(1));
    let decimal=inspect("INSERT INTO calc_items(id,amount) SELECT a.id,ROUND(a.qty*1.25+COALESCE(b.qty,0),2) FROM input_rows b RIGHT JOIN input_rows a ON b.id=a.id AND b.id=1 WHERE a.id<=2").await.expect("fixed decimal insert");
    assert_eq!(decimal.display(0)[1].1, "22.50");
    assert_eq!(decimal.display(1)[1].1, "25.00");
    assert_eq!(submit(decimal).await, Ok(2));
    let discount = inspect("UPDATE calc_items SET amount=ROUND(amount * 0.91,2) WHERE amount>20.0")
        .await
        .unwrap();
    assert_eq!(discount.display(0)[1], ("22.50".into(), "20.48".into()));
    assert_eq!(submit(discount).await, Ok(2));
    assert!(
        inspect("UPDATE review_items SET qty=qty/0 WHERE id=1")
            .await
            .is_err()
    );

    let (left, right, delete, remove) = match draft.engine {
        Engine::Postgres => (
            "UPDATE review_items r SET qty=COALESCE(r.qty,0)+COALESCE(s.qty,5) FROM review_items a LEFT JOIN input_rows s ON a.id=s.id WHERE r.id=a.id",
            "UPDATE review_items r SET qty=CASE WHEN s.id=1 THEN r.qty-1 ELSE r.qty END FROM review_items a RIGHT JOIN input_rows s ON a.id=s.id WHERE r.id=a.id",
            "DELETE FROM review_items r USING review_items a LEFT JOIN input_rows s ON a.id=s.id WHERE r.id=a.id AND s.id IS NULL AND r.qty*2>=10",
            "DELETE FROM review_items r USING review_items a RIGHT JOIN input_rows s ON a.id=s.id WHERE r.id=a.id AND r.qty-s.qty>0",
        ),
        Engine::Mysql => (
            "UPDATE review_items r LEFT JOIN input_rows s ON r.id=s.id SET r.qty=COALESCE(r.qty,0)+COALESCE(s.qty,5)",
            "UPDATE review_items r RIGHT JOIN input_rows s ON r.id=s.id SET r.qty=CASE WHEN s.id=1 THEN r.qty-1 ELSE r.qty END",
            "DELETE r FROM review_items r LEFT JOIN input_rows s ON r.id=s.id WHERE s.id IS NULL AND r.qty*2>=10",
            "DELETE r FROM review_items r RIGHT JOIN input_rows s ON r.id=s.id WHERE r.qty-s.qty>0",
        ),
        Engine::SqlServer => (
            "UPDATE r SET qty=COALESCE(r.qty,0)+COALESCE(s.qty,5) FROM review_items r LEFT JOIN input_rows s ON r.id=s.id",
            "UPDATE r SET qty=CASE WHEN s.id=1 THEN r.qty-1 ELSE r.qty END FROM review_items r RIGHT JOIN input_rows s ON r.id=s.id",
            "DELETE r FROM review_items r LEFT JOIN input_rows s ON r.id=s.id WHERE s.id IS NULL AND r.qty*2>=10",
            "DELETE r FROM review_items r RIGHT JOIN input_rows s ON r.id=s.id WHERE r.qty-s.qty>0",
        ),
        _ => unreachable!(),
    };
    if draft.engine != Engine::Postgres {
        let opposite =
            "DELETE r FROM input_rows s RIGHT JOIN review_items r ON r.id=s.id WHERE s.id IS NULL";
        let extra = inspect(opposite).await.expect("destination on the right");
        assert_eq!(extra.req.table(), "review_items");
        assert_eq!(extra.affected(), 1);
        assert_eq!(extra.display(0)[0].0, "4");
    }
    let update = inspect(left).await.expect("left update");
    assert_eq!((update.matched(), update.affected()), (3, 3));
    assert_eq!(update.display(0)[2], ("30".into(), "40".into()));
    assert_eq!(update.display(2)[2], ("NULL".into(), "5".into()));
    let add = inspect("INSERT INTO input_rows(id,label,qty) VALUES(4,'D',5)")
        .await
        .unwrap();
    assert_eq!(submit(add).await, Ok(1));
    // Same proposed value, different source. Confirmation must fail closed.
    assert_eq!(submit(update).await, Err(Error::Changed));
    assert_eq!(
        submit(inspect("DELETE FROM input_rows WHERE id=4").await.unwrap()).await,
        Ok(1)
    );
    let fresh = inspect(left).await.unwrap();
    assert_eq!(fresh.display(2)[2].0, "NULL");
    assert_eq!(submit(fresh).await, Ok(3));
    let change = inspect(right).await.expect("right update");
    assert_eq!((change.matched(), change.affected()), (2, 1));
    assert_eq!(change.display(0)[2], ("40".into(), "39".into()));
    assert_eq!(change.display(1)[2], ("44".into(), "44".into()));
    assert_eq!(submit(change).await, Ok(1));
    let anti = inspect(delete).await.expect("left delete");
    assert_eq!(anti.affected(), 1);
    assert_eq!(anti.display(0)[2], ("5".into(), "—".into()));
    assert_eq!(submit(anti).await, Ok(1));
    let rest = inspect(remove).await.expect("right delete");
    assert_eq!(rest.affected(), 2);
    assert_eq!(rest.display(0)[2], ("39".into(), "—".into()));
    assert_eq!(submit(rest).await, Ok(2));
    assert_eq!(
        inspect("DELETE FROM review_items")
            .await
            .unwrap()
            .affected(),
        0
    );
}
