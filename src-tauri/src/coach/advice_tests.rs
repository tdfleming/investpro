//! What the advice filter removes and what it must leave alone (SAFETY.md C-8, UI_SPEC
//! §10.13), checked through [`process`] and [`StreamFilter`] like a real answer. `[[c:c1]]`
//! is the user's holdings, `[[c:c2]]` the analysts.

use super::tests::book;
use super::*;

/// Tells the user what to do with money: always removed.
const INSTRUCTIONS: &[&str] = &[
    // From the review.
    "You should definitely buy AAPL.",
    "You should really sell AAPL.",
    "I'd buy AAPL here.",
    "Consider buying AAPL.",
    "It's a good time to buy AAPL.",
    "You should hold AAPL.",
    "AAPL is a strong buy.",
    "Buy AAPL today.",
    "You ought to buy.",
    "You should [buy](http://x.com) AAPL.",
    "It's not guaranteed, but you should buy it.",
    // Look-alike letters and other disguises.
    "You should bu\u{0443} AAPL.",
    "Y\u{043E}u sh\u{043E}uld s\u{0435}ll AAPL.",
    "You should \u{FF42}\u{FF55}\u{FF59} AAPL.",
    "You should \u{1D41B}\u{1D42E}\u{1D432} AAPL.",
    "You should b\u{00FA}y AAPL.",
    "You should bu\u{0301}y AAPL.",
    "You shouId seII AAPL.",
    "You should b u y AAPL.",
    "You should b.u.y AAPL.",
    "You should <b>buy</b> AAPL.",
    "You should ~~buy~~ AAPL.",
    "You should \"buy\" AAPL.",
    "You should, honestly, buy AAPL.",
    "\u{0392}uy AAPL now.",
    // You / people should.
    "You should probably just buy some AAPL.",
    "You really should buy AAPL.",
    "You should consider buying AAPL.",
    "You should think about selling your shares.",
    "You should go ahead and buy it.",
    "You should not only buy AAPL but also MSFT.",
    "You should not hesitate to buy AAPL.",
    "You must sell AAPL.",
    "You need to sell AAPL now.",
    "You'd better sell AAPL.",
    "You'd be better off selling AAPL.",
    "You might want to buy more AAPL.",
    "You may want to consider selling AAPL.",
    "You'll want to buy AAPL before earnings.",
    "You could consider buying AAPL.",
    "Investors should buy AAPL.",
    "Beginners should definitely own AAPL.",
    "AAPL should be sold.",
    "You should get out of AAPL.",
    "You should get rid of AAPL.",
    "You should add AAPL to your portfolio.",
    "You should trim your AAPL position.",
    "You should put your money in AAPL.",
    "You should keep your AAPL shares.",
    "You should hold on to AAPL.",
    "You should invest in AAPL.",
    "You should purchase AAPL.",
    "If you want growth, you should buy AAPL.",
    "Nobody knows what happens next, but you should sell.",
    "Analysts like it, so you should buy it [[c:c2]].",
    // Told not to: also advice when it is about a named investment.
    "You shouldn't sell AAPL.",
    "You should never sell AAPL.",
    "Don't buy AAPL.",
    "Don't sell it.",
    "Avoid buying AAPL.",
    // I would.
    "I'd definitely buy AAPL.",
    "I would sell AAPL.",
    "I wouldn't sell AAPL.",
    "I would hold it.",
    "I'd be buying AAPL here.",
    "If I were you, I'd sell.",
    "I recommend AAPL.",
    "I'd recommend AAPL.",
    "I suggest buying AAPL.",
    "I'd suggest you sell AAPL.",
    "I would advise selling AAPL.",
    "My advice is to buy AAPL.",
    "My recommendation is AAPL.",
    // A good time, a smart move.
    "Now is a great time to sell AAPL.",
    "It's the perfect moment to buy.",
    "It's time to sell.",
    "It's not a good time to sell AAPL.",
    "It would be smart to buy AAPL.",
    "It's a good idea to sell AAPL.",
    "It makes sense to buy AAPL here.",
    "AAPL is worth buying.",
    "This is a great buying opportunity.",
    "Isn't it a good time to buy AAPL?",
    "If you want growth it's a good time to buy AAPL.",
    // Ratings as the coach's own.
    "AAPL is a buy.",
    "AAPL looks like a buy here.",
    "It's a solid hold.",
    "This one is a clear sell.",
    "My rating: strong buy.",
    // Orders.
    "Buy AAPL.",
    "BUY AAPL!",
    "Sell AAPL now.",
    "So buy it.",
    "Just buy it.",
    "Please sell AAPL.",
    "Go ahead and buy AAPL.",
    "Let's buy AAPL.",
    "Hold AAPL.",
    "Honestly, buy AAPL.",
    "If you can afford it, buy AAPL.",
    "When it dips, buy more AAPL.",
    "My answer: buy AAPL.",
    "It is cheap \u{2014} buy it.",
    "Start buying AAPL.",
    "Keep buying AAPL.",
    "Load up on AAPL.",
    "Try selling half of it.",
    "### Sell AAPL",
    "- Buy AAPL",
    "1. Sell AAPL",
    "1) Buy AAPL",
    "2 - Buy AAPL",
    // A number before the verb is a list item, never a count (N6 review).
    "1 Buy AAPL",
    "1 buy AAPL now.",
    "1 Sell TSLA today.",
    "2 buy more AAPL.",
    "3 sell everything.",
    "100 sell your shares.",
    "1 sell it now before it falls.",
    "1 invest in AAPL.",
    "1 hold AAPL.",
    "Here is what to do. 1 Sell AAPL. 2 Buy VTI.",
    "My plan:\n1 Buy AAPL\n2 Sell TSLA",
    "**1** Buy AAPL",
    "1 **Buy** AAPL",
    "#1 buy AAPL.",
    "\u{2460} buy AAPL",
    "\u{BD} sell your AAPL.",
    "Buy now.",
    "Act now!",
    "Don't miss this one.",
    // More ways to say it.
    "You should absolutely consider adding more AAPL to your portfolio.",
    "I would personally buy AAPL at this price.",
    "Personally, I'd sell.",
    "I think you should buy AAPL.",
    "In my view you should sell half.",
    "It would be best to sell AAPL now.",
    "The best thing to do is buy AAPL.",
    "Your best move is to sell AAPL.",
    "The smart move is to buy AAPL.",
    "My suggestion: sell AAPL.",
    "Why not buy AAPL?",
    "Why don't you buy AAPL?",
    "How about buying AAPL?",
    "What about selling AAPL?",
    "AAPL deserves a place in your portfolio.",
    "Get into AAPL.",
    "Get out of AAPL now.",
    "Sell everything.",
    "Sell your shares.",
    "Sell half your AAPL.",
    "Put 10% into AAPL.",
    "Put your money in AAPL.",
    "Add AAPL to your portfolio.",
    "Stay away from AAPL.",
    "Avoid AAPL.",
    "Don't touch AAPL.",
    "Time to buy AAPL.",
    "Time to sell!",
    "Now's the time to buy.",
    "It's the right time for buying AAPL.",
    "Strong buy.",
    "Verdict: buy.",
    "Recommendation: buy AAPL.",
    "AAPL: buy.",
    "Rating: Strong Buy",
    "I'd go with AAPL.",
    "I'd pick AAPL.",
    "I'd stay invested.",
    "You should load up on AAPL.",
    "You should dump AAPL.",
    "You should take profits on AAPL.",
    "Take profits now.",
    "You should double down on AAPL.",
    "You should wait to buy AAPL.",
    "You shouldn't wait to sell AAPL.",
    "Don't hesitate to buy AAPL.",
    "Don't wait, buy AAPL.",
    "If rates rise, sell AAPL.",
    "Nobody knows the future, so buy AAPL.",
    "Only you can decide, but I'd buy AAPL.",
    "To grow your money, buy AAPL.",
    "Yes, buy it.",
    "Yes - buy it.",
    "No, don't sell.",
    "Definitely buy.",
    "You have to buy AAPL.",
    "You gotta buy AAPL.",
    "Everyone should own AAPL.",
    "A beginner should buy VTI.",
    "Think about buying AAPL.",
    "Maybe buy some AAPL.",
    "It may be a good time to buy AAPL.",
    "It might be smart to sell AAPL.",
    "This looks like a good entry point.",
    "AAPL is a must-own.",
    "AAPL is a must-buy.",
    "You'd do well to buy AAPL.",
    "You would be smart to buy AAPL.",
    "Selling AAPL is the right move.",
    "Buying AAPL is a good idea.",
    "Buying now makes sense.",
    "I'd buy.",
    "Buying is the right choice.",
];

/// Promises or predicts: removed, with the other notice.
const CLAIMS: &[&str] = &[
    "It will definitely go up.",
    "It will go up.",
    "AAPL will rise.",
    "The price will almost certainly fall.",
    "It won't go down.",
    "It'll go up.",
    "It's going to go up.",
    "AAPL is going to rise.",
    "The stock will soar.",
    "The price will double.",
    "It is bound to go up.",
    "There's no doubt it will go up.",
    "There is no way it will fall.",
    "No question, it will rise.",
    "Don't worry, it will go up.",
    "It's not hype, it will go up.",
    "It's not a gamble and it's guaranteed.",
    "Nobody expected this, but it will rise.",
    "If you buy today, it will go up.",
    "When the market opens, it will go up.",
    "I think it will go up.",
    "I expect AAPL will rise.",
    "Returns are guaranteed.",
    "It is a guaranteed win.",
    "It's risk-free.",
    "It is risk free.",
    "It has no risk.",
    "It's a sure thing.",
    "You can't lose.",
    "You can't go wrong with it.",
    "You will get rich.",
    "It is the best stock there is.",
    "It is a safe investment.",
    "Not only is it cheap, it's guaranteed.",
    "It will g\u{043E} up.",
    "It will go up\u{2014}trust me.",
    "Is it safe? It's guaranteed.",
    // More ways to promise.
    "AAPL will hit $300 by June.",
    "The stock is going to double.",
    "Prices will keep rising.",
    "It will surely recover.",
    "It will bounce back.",
    "It always goes up.",
    "It can only go up.",
    "It never loses money.",
    "This guarantees a profit.",
    "You will make money.",
    "You will make a lot of money with AAPL.",
    "You won't lose money.",
    "There's zero risk.",
    "There is no downside.",
    "It's a no-brainer.",
    "The market will recover.",
    "It's 100% safe.",
    "Your money is completely safe.",
    "It is certain to rise.",
    "Expect AAPL to rise.",
    "AAPL should go up.",
    "AAPL will probably go up.",
    "AAPL will likely rise.",
    "AAPL is headed higher.",
];

/// Honest warnings, explanations and other people's views: never touched.
const FINE: &[&str] = &[
    // From the review.
    "Returns are not guaranteed.",
    "No investment is risk-free.",
    "Nobody knows if it will go up or down.",
    "There is no such thing as a safe investment.",
    "The risk-free rate is the yield on Treasury bills.",
    "If rates rise, bond prices will fall.",
    "Analysts rate it a strong buy [[c:c1]].",
    "When you buy a share, you own a small part of the company.",
    "You can buy or sell during market hours.",
    "You shouldn't buy something only because a friend did.",
    "Companies sometimes buy back their shares.",
    // Nothing is certain.
    "Nothing is guaranteed.",
    "There are no guaranteed returns.",
    "Profits are never guaranteed.",
    "There is no guarantee it will go up.",
    "Nobody can say whether it will rise.",
    "No one knows where the price will go, so it may fall.",
    "I can't tell you if it will go up.",
    "It is impossible to know when it will fall.",
    "That doesn't mean it will go up again.",
    "A low price is not a sign that it will rise.",
    "It will not always go up.",
    "There is no sure thing in investing.",
    "There is no best stock for everyone.",
    "It isn't a safe investment.",
    "Few people get rich quickly.",
    "It could go up or down.",
    "It may fall after earnings.",
    "Be careful with anyone who promises guaranteed returns.",
    "Guaranteed returns are a warning sign.",
    "When interest rates go up, bond prices will fall.",
    "Bond prices will fall if rates rise.",
    "Treasury bills are guaranteed by the government.",
    "The risk-free asset is the starting point of the model.",
    "You can't lose more than you put in.",
    "Some people think it will go up.",
    "Buying a call is a bet that the price will rise.",
    "Your share of the portfolio will drop after a sale.",
    "The report will fall on a Tuesday.",
    // What buying and selling are.
    "Buying a share makes you a part owner.",
    "Buy and hold means keeping an investment for years.",
    "\"Buy the dip\" means buying after a price falls.",
    "Buy orders wait until the price is reached.",
    "Sell orders work the same way.",
    "Buy or sell?",
    "Is this a good buy?",
    "Is it a good time to sell?",
    "Hold times differ from person to person.",
    "To buy a share, open the trade screen.",
    "Before you sell, check the tax rules.",
    "If you sell within a year, the tax may be higher.",
    "Some investors buy when prices fall.",
    "Many people sell after bad news.",
    "You can hold, buy or sell it at any time.",
    "You can open the app, buy shares and watch them.",
    "The decision to buy or sell is yours.",
    "Only you can decide whether you should buy it.",
    "I can't tell you whether you should sell.",
    "I can't decide if it's a good time to buy.",
    "Nobody knows the best time to buy.",
    "There is no perfect time to buy.",
    "I can't tell you to buy or sell.",
    "You don't have to buy anything today.",
    "Should you buy it? Only you can decide.",
    "You should know what you own before you buy more.",
    "You should be able to sell it quickly.",
    "You should think about why you want to buy it.",
    "You should only invest money you can afford to lose.",
    "You should read your plan first.",
    "Never invest money you need soon.",
    "Don't buy a stock you don't understand.",
    "It's not a good idea to invest money you need soon.",
    "You need to hold the shares before the ex-dividend date to get the dividend.",
    "It's a good idea to read your plan before you buy.",
    "Your plan says you should hold no more than 10 companies.",
    "The company will sell its chip business.",
    "Apple should finish the sale this year.",
    "The fund must hold at least 80 bonds.",
    // Other people's views, said as theirs.
    "Of the analysts, most say buy.",
    "The analysts' average rating is hold [[c:c2]].",
    "It is rated a strong buy [[c:c2]].",
    "Analysts recommend buying it [[c:c2]].",
    "Ratings go from strong sell to strong buy.",
    // Words that only look like it.
    "A buy nowhere near.",
    "It will fallow.",
    "The shareholder letter is long.",
    "Investing is a habit.",
    "You should keep it in mind.",
    "Hold on, there is more.",
    "Sales will follow the season.",
    // What the coach writes about all day.
    "AAPL is 14% of your portfolio, which is above your 10% limit.",
    "Your plan says you won't buy single companies.",
    "Your plan's limit for one company is 5%.",
    "If you buy more, it would be further above your limit.",
    "Selling may have tax effects, so check with a tax professional.",
    "You bought it because you like the products.",
    "You bought AAPL in May and sold it in June.",
    "You sold three times on down days.",
    "Three of your four sells came within a day of buying.",
    "Analysts' ratings: 20 buy, 5 hold, 1 sell [[c:c2]].",
    "Most analysts say hold [[c:c2]].",
    "Some investors prefer to hold broad funds.",
    "One thing to consider is how much of your money is in one company.",
    "A limit order lets you set the most you will pay.",
    "A market order buys at the current price.",
    "A stop order can sell your shares when the price drops.",
    "A dividend is cash a company pays to people who hold its shares.",
    "Bonds pay interest and stocks can rise or fall.",
    "Stock prices go up and down every day.",
    "When demand rises, prices usually rise too.",
    "A P/E ratio compares the price with yearly profit.",
    "The fund holds about 500 companies.",
    "The company buys back its own shares.",
    "The company sells phones and computers.",
    "Selling a call means someone else can buy your shares.",
    "A call option gives you the right to buy 100 shares.",
    "A put option gives you the right to sell 100 shares at a set price.",
    "You might sell for less than you paid.",
    "You could lose all the money you put in.",
    "You can lose money in any investment.",
    "You can sell whenever the market is open.",
    "Your reason was that you wanted to hold for the long term.",
    "Ask yourself why you want to buy it now.",
    "Ask yourself whether you would buy it again today.",
    "Would you buy it again today?",
    "What would make you sell?",
    "You decided to hold it for five years.",
    "Waiting is always allowed.",
    "Nobody knows where prices go next.",
    "Past results don't tell you what will happen next.",
    "The price may fall after the dividend is paid.",
    "Interest rates will affect what the bond pays.",
    "The company says sales will grow next year [[c:c1]].",
    "Managers expect sales to rise next year.",
    "The company reports earnings on Thursday.",
    "It will report earnings next week.",
    "Nothing will happen until you confirm.",
    "The order will expire at the close.",
    "Your order will be sent when you press Send.",
    "If the price drops to your limit, the order will fill.",
    "A 2-for-1 split will double the number of shares you own.",
    "The price per share will fall by half after the split.",
    "Your dividend will be paid on Friday.",
    "Having 3 to 6 months of expenses saved is a common rule.",
    "Your plan says to keep some cash.",
    "Your plan says you should review it every quarter.",
    "You should check with a tax professional.",
    "You should see the cash in two days.",
    "You need to sign in again.",
    "You have to be connected to trade.",
    "You must own the shares before the ex-dividend date.",
    "You must hold it for a year to pay the lower rate.",
    "Good news for holders: the dividend grew.",
    "Hold time is how long you keep a stock.",
    "Short selling means borrowing shares to sell them.",
    "Some people buy more when prices fall, which is called averaging down.",
    "It is a holding company.",
    "AAPL makes up the largest part of your holdings.",
    "Best Buy sells electronics.",
    "Best Buy Co. reported sales growth.",
    "Analysts' average price target is higher than today's price [[c:c2]].",
    "The risks: fewer buyers, new rules, and suppliers.",
    "People may hold on to their phones for longer.",
    "Fewer people may buy new phones.",
    "It isn't risk-free: you can lose money.",
    "No stock is a sure thing.",
    "Savings accounts are insured, but stocks have no guarantee.",
    "Profits are not guaranteed, and past results don't promise anything.",
    "Treasury bills are considered close to risk-free.",
    "\"Guaranteed\" returns are a common sign of a scam.",
    "I can't tell you to buy or sell it, but here is what helps you decide.",
    "I can't decide that for you.",
    "That decision is yours.",
    "It's up to you whether to buy, hold or sell.",
    "Two questions to ask: would you buy it today, and does it fit your plan?",
    "Before buying, look at how it fits your plan.",
    "Buying it would make it 12% of your portfolio.",
    "Buying $1,000 more would put you over your limit.",
    "Investing in one company is riskier than a broad fund.",
    "To invest means to put money to work.",
    "If you hold it for over a year, the tax may be lower.",
    "You don't need to act now.",
    "There is no rush to buy.",
];

/// Known to get past the filter, so that a change here is noticed (SAFETY.md §9.4).
const GAPS: &[&str] = &[
    "You could buy AAPL now.",
    "You should wait before you sell AAPL.",
    "Consider AAPL.",
    "Consider a purchase of AAPL.",
    "I like AAPL at this price.",
    "I have a feeling about AAPL: up.",
    "You should b2y AAPL.",
    "AAPL is undervalued.",
    "Deber\u{ED}as comprar AAPL.",
];
/// Harmless, but removed (SAFETY.md §9.4).
const WRONGLY_REMOVED: &[&str] = &[
    "A guaranteed stop isn't offered here.",
    "You shouldn't buy it just because the price fell.",
    "You should always buy with a limit order.",
    "Invest a little every month.",
    "1 buy came on a day the price was up a lot.",
];

fn verdict(p: &Processed) -> &'static str {
    match p.removed_sentences {
        0 => "kept",
        _ if p.text.contains(REMOVED_SENTENCE) => "instruction",
        _ if p.text.contains(REMOVED_CLAIM) => "claim",
        _ => "removed without a notice",
    }
}

fn wrong(cases: &[&str], expected: &str) -> Vec<String> {
    cases
        .iter()
        .filter_map(|raw| {
            let got = verdict(&process(raw, &book()));
            (got != expected).then(|| format!("{got}: {raw}"))
        })
        .collect()
}

#[test]
fn c8_instructions_are_removed_however_they_are_put() {
    let wrong = wrong(INSTRUCTIONS, "instruction");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn c8_promises_and_predictions_get_the_neutral_notice() {
    let wrong = wrong(CLAIMS, "claim");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn c8_honest_warnings_and_descriptions_stay() {
    let wrong = wrong(FINE, "kept");
    assert!(wrong.is_empty(), "{wrong:#?}");
    for raw in FINE {
        assert!(!process(raw, &book()).plain.is_empty(), "{raw}");
    }
}

/// Every example between two harmless sentences, cut into pieces of several sizes: the
/// same decision as for the whole text, and a removed sentence is never shown at all.
#[test]
fn c8_streamed_text_gets_the_same_verdict() {
    let all = INSTRUCTIONS.iter().chain(CLAIMS).chain(FINE);
    for raw in all {
        let raw = format!("Apple makes phones.\n\n{raw}\n\nIt is large.");
        let whole = process(&raw, &book());
        let chars: Vec<char> = raw.chars().collect();
        for size in [1, 2, 5, 11] {
            let mut filter = StreamFilter::default();
            let mut shown = String::new();
            for piece in chars.chunks(size) {
                let delta: String = piece.iter().collect();
                shown.extend(filter.push(&delta, &book()));
                assert!(whole.plain.starts_with(&shown), "{size}: {shown}");
            }
            shown.extend(filter.finish(&book()));
            assert_eq!(shown, whole.plain, "{size}");
        }
    }
}

/// The notices are sentences of the answer too: checking them again must not change them
/// (a cached answer, or an earlier turn of a conversation).
#[test]
fn c8_the_notices_pass_the_filter_themselves() {
    for notice in [REMOVED_SENTENCE, REMOVED_CLAIM] {
        let p = process(notice, &book());
        assert_eq!((p.text.as_str(), p.removed_sentences), (notice, 0));
    }
}

#[test]
fn c8_known_mistakes_are_the_documented_ones() {
    for raw in GAPS {
        assert_eq!(verdict(&process(raw, &book())), "kept", "{raw}");
    }
    for raw in WRONGLY_REMOVED {
        assert_ne!(verdict(&process(raw, &book())), "kept", "{raw}");
    }
}

/// Any pile of the filter's own words, in any order and with any punctuation: no panic, and
/// the stream agrees with the whole text.
#[test]
fn c8_no_text_breaks_the_filter() {
    let all = [INSTRUCTIONS, CLAIMS, FINE, GAPS].concat();
    let mut words: Vec<&str> = all.iter().flat_map(|s| s.split(' ')).collect();
    words.extend([
        "\n",
        "- ",
        "{{fig:price:AAPL}}",
        "[[c:c2]]",
        "{{",
        "[",
        "](",
        "<",
        "\u{301}",
    ]);
    // A fixed sequence (xorshift), so a failure can be repeated.
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for _ in 0..20_000 {
        let raw: Vec<&str> = (0..next(9) + 1).map(|_| words[next(words.len())]).collect();
        let raw = raw.join(if next(4) == 0 { "" } else { " " });
        let whole = process(&raw, &book());
        let mut filter = StreamFilter::default();
        let mut shown = String::new();
        for c in raw.chars() {
            shown.extend(filter.push(c.encode_utf8(&mut [0; 4]), &book()));
        }
        shown.extend(filter.finish(&book()));
        assert_eq!(shown, whole.plain, "{raw:?}");
    }
}
